//! 手机远程控制链路的线协议帧：中转与两端共用，单帧 JSON、上限 16 MiB。
//!
//! 分两层：`Frame` 是端与中转之间的链路帧（hello 配对、data 透传、心跳）；
//! `Payload` 是房间内两端之间的业务帧（命令回环与事件推送），中转不解析。
use serde::{Deserialize, Serialize};

/// 单帧序列化后的字节上限；超限帧直接拒绝，不做分片。
///
/// 大会话的时间线快照经单帧 `cmd-res` 回传（实测数千条事件可达数 MB），
/// 上限须覆盖全量快照场景；再大的会话仍会发送失败并表现为命令超时，
/// 属已知边界（见 spec「单帧上限」）。
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// 端角色：桌面设备与手机浏览器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Device,
    Phone,
}

/// 中转层错误码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// 配对码不存在或已被使用。
    PairInvalid,
    /// 配对码已过有效期。
    PairExpired,
    /// 房间令牌无效或房间已回收。
    RoomGone,
    /// 房间内已有手机连接。
    PhoneBusy,
    /// hello 之外的帧或字段不合法。
    Protocol,
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::PairInvalid => "PAIR_INVALID",
            Self::PairExpired => "PAIR_EXPIRED",
            Self::RoomGone => "ROOM_GONE",
            Self::PhoneBusy => "PHONE_BUSY",
            Self::Protocol => "PROTOCOL",
        };
        f.write_str(text)
    }
}

/// 链路帧：端 ↔ 中转。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Frame {
    /// 连接后首帧；`token` 为重连凭据，`pair` 为手机扫码配对码。
    Hello {
        role: Role,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair: Option<String>,
        #[serde(default)]
        version: String,
        /// 桌面前端归档哈希（hex SHA-256），供中转判断是否需要重推；手机不带。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dist_hash: Option<String>,
    },
    /// 绑定结果；`paired:false` 时 `pair_code` 是待扫码的配对码。
    HelloOk {
        token: String,
        paired: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair_code: Option<String>,
        /// 中转告知桌面前端归档是否需要推送（缓存缺失或哈希不同）；缺省由桌面按需兜底。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dist_needed: Option<bool>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
    /// 房间内双向透传，`payload` 由两端自行解释，中转不解析。
    Data {
        payload: serde_json::Value,
    },
    /// 桌面向中转推送前端构建产物归档（tar.gz 的 base64）；仅桌面角色可发。
    DistPush {
        version: String,
        /// 归档 SHA-256（hex）；与房间缓存一致时中转跳过解压直接确认。
        hash: String,
        data: String,
    },
    /// 中转对 `DistPush` 的处理结果。
    DistAck {
        ok: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        message: String,
    },
    /// 对端（角色 `peer`）上线/下线信号，由中转生成发送给另一方。
    PeerState {
        peer: Role,
        online: bool,
    },
    Ping,
    Pong,
}

/// 命令回环错误（业务层）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CmdError {
    pub code: String,
    pub message: String,
}

impl CmdError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// 业务帧：手机 ↔ 桌面（`Frame::Data.payload` 内部）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Payload {
    /// 手机请求执行桌面的命令（Tauri 命令名与参数原样转发）。
    Cmd {
        id: u64,
        name: String,
        #[serde(default)]
        params: serde_json::Value,
    },
    /// 命令结果；`error` 为命令层的 `{code, message}`。
    CmdRes {
        id: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<CmdError>,
    },
    /// 桌面运行时事件的实时推送（durable/delta/status）。
    Event { live: serde_json::Value },
}

/// 反序列化链路帧；超出 [`MAX_FRAME_BYTES`] 的输入拒绝。
pub fn parse_frame(raw: &str) -> Result<Frame, serde_json::Error> {
    if raw.len() > MAX_FRAME_BYTES {
        return Err(<serde_json::Error as serde::de::Error>::custom(format!(
            "frame exceeds {} MiB limit",
            MAX_FRAME_BYTES / (1024 * 1024)
        )));
    }
    serde_json::from_str(raw)
}

/// 序列化链路帧；超过 [`MAX_FRAME_BYTES`] 拒绝发送。
pub fn write_frame(frame: &Frame) -> Result<String, serde_json::Error> {
    let text = serde_json::to_string(frame)?;
    if text.len() > MAX_FRAME_BYTES {
        return Err(<serde_json::Error as serde::de::Error>::custom(format!(
            "frame exceeds {} MiB limit",
            MAX_FRAME_BYTES / (1024 * 1024)
        )));
    }
    Ok(text)
}

/// 构造透传业务帧。
pub fn data_frame(payload: &Payload) -> Result<Frame, serde_json::Error> {
    Ok(Frame::Data {
        payload: serde_json::to_value(payload)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_roundtrip_keeps_optional_fields() {
        let frame = Frame::Hello {
            role: Role::Device,
            name: "work-pc".into(),
            token: Some("t1".into()),
            pair: None,
            version: "0.1.0".into(),
            dist_hash: None,
        };
        let text = write_frame(&frame).unwrap();
        assert!(
            !text.contains("pair"),
            "None 字段不应出现在线格式中：{text}"
        );
        assert_eq!(parse_frame(&text).unwrap(), frame);
    }

    #[test]
    fn ping_pong_uses_bare_type_tag() {
        assert_eq!(parse_frame(r#"{"type":"ping"}"#).unwrap(), Frame::Ping);
        let text = write_frame(&Frame::Pong).unwrap();
        assert_eq!(text, r#"{"type":"pong"}"#);
    }

    #[test]
    fn data_payload_roundtrip() {
        let payload = Payload::Cmd {
            id: 7,
            name: "session_send".into(),
            params: serde_json::json!({"sessionId": "s1", "text": "hi"}),
        };
        let frame = data_frame(&payload).unwrap();
        match parse_frame(&write_frame(&frame).unwrap()).unwrap() {
            Frame::Data { payload: decoded } => {
                assert_eq!(decoded, serde_json::to_value(&payload).unwrap())
            }
            other => panic!("expected data frame, got {other:?}"),
        }
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let big = "x".repeat(MAX_FRAME_BYTES + 1);
        assert!(parse_frame(&big).is_err());
        let frame = Frame::Error {
            code: ErrorCode::Protocol,
            message: big,
        };
        assert!(write_frame(&frame).is_err());
    }

    // 大会话全量快照经单帧 cmd-res 回传：数 MB 的负载必须能完整往返。
    #[test]
    fn multi_megabyte_payload_roundtrips() {
        let big = "x".repeat(3 * 1024 * 1024);
        let payload = Payload::CmdRes {
            id: 9,
            ok: true,
            result: Some(serde_json::Value::String(big)),
            error: None,
        };
        let frame = data_frame(&payload).unwrap();
        match parse_frame(&write_frame(&frame).unwrap()).unwrap() {
            Frame::Data { payload: decoded } => {
                let back = serde_json::from_value::<Payload>(decoded).unwrap();
                assert_eq!(back, payload);
            }
            other => panic!("expected data frame, got {other:?}"),
        }
    }

    #[test]
    fn dist_push_roundtrip_keeps_base64_payload() {
        let frame = Frame::DistPush {
            version: "0.5.0".into(),
            hash: "abc123".into(),
            data: "aGVsbG8=".into(),
        };
        let text = write_frame(&frame).unwrap();
        assert!(text.contains(r#""type":"dist-push""#), "{text}");
        assert_eq!(parse_frame(&text).unwrap(), frame);
    }

    #[test]
    fn dist_ack_roundtrip_with_default_message() {
        let frame = Frame::DistAck {
            ok: true,
            message: String::new(),
        };
        let text = write_frame(&frame).unwrap();
        assert_eq!(text, r#"{"type":"dist-ack","ok":true}"#);
        assert_eq!(parse_frame(&text).unwrap(), frame);
        let with_message = Frame::DistAck {
            ok: false,
            message: "bad archive".into(),
        };
        assert_eq!(
            parse_frame(&write_frame(&with_message).unwrap()).unwrap(),
            with_message
        );
    }

    #[test]
    fn hello_and_hello_ok_carry_dist_fields_when_present() {
        let hello = Frame::Hello {
            role: Role::Device,
            name: "work-pc".into(),
            token: Some("t1".into()),
            pair: None,
            version: "0.5.0".into(),
            dist_hash: Some("abc123".into()),
        };
        let text = write_frame(&hello).unwrap();
        assert!(text.contains(r#""dist_hash":"abc123""#), "{text}");
        assert_eq!(parse_frame(&text).unwrap(), hello);
        let ok = Frame::HelloOk {
            token: "t1".into(),
            paired: true,
            pair_code: None,
            dist_needed: Some(true),
        };
        let ok_text = write_frame(&ok).unwrap();
        assert!(ok_text.contains(r#""dist_needed":true"#), "{ok_text}");
        assert_eq!(parse_frame(&ok_text).unwrap(), ok);
    }

    #[test]
    fn hello_without_dist_fields_stays_clean_on_the_wire() {
        let hello = Frame::Hello {
            role: Role::Phone,
            name: "phone".into(),
            token: Some("t1".into()),
            pair: None,
            version: "0.5.0".into(),
            dist_hash: None,
        };
        let text = write_frame(&hello).unwrap();
        assert!(
            !text.contains("dist"),
            "None 字段不应出现在线格式中：{text}"
        );
        let ok = Frame::HelloOk {
            token: "t1".into(),
            paired: false,
            pair_code: None,
            dist_needed: None,
        };
        assert!(!write_frame(&ok).unwrap().contains("dist"));
    }

    #[test]
    fn error_code_uses_screaming_snake_case() {
        let frame = Frame::Error {
            code: ErrorCode::RoomGone,
            message: "room recycled".into(),
        };
        assert_eq!(
            write_frame(&frame).unwrap(),
            r#"{"type":"error","code":"ROOM_GONE","message":"room recycled"}"#
        );
    }
}
