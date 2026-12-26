use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::ffi::{c_char, c_int, CStr};

use crate::utils::errcode;

/// 输出缓冲区最大长度（包括结尾 null）
/// 调用者必须保证 `json_out` 至少有 `MAX_OUTPUT_LEN` 字节可用空间。
pub const MAX_OUTPUT_LEN: usize = 1024 * 1024;

/// 将 C 字符串指针转换为 &str。
///
/// # Safety
/// - `ptr` 必须指向一个以 null 结尾的有效 C 字符串；
/// - 该字符串在返回的 `&str` 生命周期内必须保持有效。
pub unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Result<&'a str, (i32, String)> {
    if ptr.is_null() {
        return Err((errcode::ERR_JSON_IN_NULL, "json_in is null".to_string()));
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| (errcode::ERR_INVALID_UTF8, "invalid utf-8".to_string()))
}

/// 解析 JSON 输入为指定类型 T。
///
/// # Safety
/// 同 [`cstr_to_str`]。
pub unsafe fn parse_json_input<T: DeserializeOwned>(
    ptr: *const c_char,
) -> Result<T, (i32, String)> {
    let body = unsafe { cstr_to_str(ptr) }?;
    serde_json::from_str::<T>(body)
        .map_err(|e| (errcode::ERR_INVALID_JSON, format!("invalid json: {}", e)))
}

/// 将 JSON 值写入 C 缓冲区，并确保 null 结尾。
///
/// 成功返回 0；`json_out` 为 null 返回 -1；内容过长返回 -2。
fn write_json_out(json_out: *mut c_char, value: Value) -> c_int {
    let out_str = value.to_string();
    let bytes = out_str.as_bytes();

    if json_out.is_null() {
        return -1;
    }

    // 检查是否超出缓冲区（包括结尾 null）
    if bytes.len() >= MAX_OUTPUT_LEN {
        return -2;
    }

    debug_assert!(bytes.len() < MAX_OUTPUT_LEN);

    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), json_out as *mut u8, bytes.len());
        *json_out.add(bytes.len()) = 0;
    }

    0
}

/// 在 FFI 边界捕获 panic，避免 unwind 跨过 `extern "C"` 导致宿主进程 abort。
///
/// 发生 panic 时返回统一错误 JSON（`ERR_PANIC`），并尽量保持进程存活。
pub fn guard<F>(json_out: *mut c_char, f: F) -> c_int
where
    F: FnOnce() -> c_int,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(ret) => ret,
        Err(_) => write_error(json_out, errcode::ERR_PANIC, "internal panic"),
    }
}

/// 返回错误 JSON
/// 错误响应格式：{ "code": 错误码, "data": null, "msg": 错误信息 }
pub fn write_error(json_out: *mut c_char, code: i32, msg: &str) -> c_int {
    write_json_out(
        json_out,
        json!({
            "code": code,
            "data": null,
            "msg": msg
        }),
    )
}

/// 返回成功 JSON
/// 成功响应格式：{ "code": 200, "data": 数据对象, "msg": 提示信息 }
pub fn write_success(json_out: *mut c_char, msg: &str, data: Value) -> c_int {
    write_json_out(
        json_out,
        json!({
            "code": errcode::CODE_SUCCESS,
            "data": data,
            "msg": msg
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer() -> Vec<c_char> {
        vec![0 as c_char; MAX_OUTPUT_LEN]
    }

    #[test]
    fn write_json_out_null_buffer_returns_minus_one() {
        assert_eq!(
            write_json_out(std::ptr::null_mut(), Value::Null),
            -1,
            "json_out 为 null 时应返回 -1"
        );
    }

    #[test]
    fn write_json_out_accepts_max_boundary() {
        let mut buf = buffer();
        // JSON 字符串 = 内容 + 两个引号，最终长度 MAX_OUTPUT_LEN - 1
        let value = Value::String("a".repeat(MAX_OUTPUT_LEN - 3));
        assert_eq!(write_json_out(buf.as_mut_ptr(), value), 0);
        assert_eq!(buf[MAX_OUTPUT_LEN - 1], 0, "结尾必须写入 NUL");
    }

    #[test]
    fn write_json_out_rejects_oversized_output() {
        let mut buf = buffer();
        // JSON 长度恰好等于 MAX_OUTPUT_LEN，包含结尾 NUL 时会越界
        let value = Value::String("a".repeat(MAX_OUTPUT_LEN - 2));
        assert_eq!(write_json_out(buf.as_mut_ptr(), value), -2);
        assert!(buf.iter().all(|b| *b == 0), "超长时不应写入缓冲区");
    }
}
