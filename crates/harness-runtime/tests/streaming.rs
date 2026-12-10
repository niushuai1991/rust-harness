use harness_contracts::ApiMode;
use harness_runtime::model::{ModelRoute, SseDecoder};

#[test]
fn fragmented_utf8_and_tool_arguments_are_reassembled() {
    let text = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"你好\",\"reasoning_content\":\"分析\",\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]}}]}\n\n",
        "data: [DONE]\n\n"
    );
    let mut decoder = SseDecoder::default();
    for byte in text.as_bytes() {
        decoder.push(&[*byte]).unwrap();
    }
    let result = decoder.finish().unwrap();
    assert_eq!(result.content, "你好");
    assert_eq!(result.reasoning, "分析");
    assert_eq!(result.calls[0].name, "read");
    assert_eq!(result.calls[0].arguments["path"], "a.txt");
}

#[test]
fn broken_stream_never_becomes_a_successful_message() {
    let mut decoder = SseDecoder::default();
    decoder
        .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n")
        .unwrap();
    assert_eq!(decoder.finish().unwrap_err().code, "INCOMPLETE_STREAM");
}

#[test]
fn multiline_sse_data_is_one_event() {
    let mut decoder = SseDecoder::default();
    decoder.push(b": heartbeat\r\ndata: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"joined\"}}]}\r\n\r\ndata: [DONE]\r\n\r\n").unwrap();
    assert_eq!(decoder.finish().unwrap().content, "joined");
}

#[test]
fn token_limit_is_not_success_even_with_done_marker() {
    let mut decoder = SseDecoder::default();
    let result = decoder.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n");
    let error = match result {
        Err(error) => error,
        Ok(_) => decoder.finish().unwrap_err(),
    };
    assert_eq!(error.code, "MODEL_TRUNCATED");
}

#[test]
fn anthropic_cut_mid_frame_reports_stream_interruption() {
    // 复现线上事故形态：thinking/text 块完整收尾后，tool_use 参数流到一半连接被关闭，
    // EOF 残留半行 data 帧应归为流中断而非协议错误。
    let route = ModelRoute {
        provider_id: "bigmodel".into(),
        api_mode: ApiMode::Anthropic,
        model: "glm-5.3-flash".into(),
        base_url: "https://example.invalid/api/anthropic".into(),
    };
    let mut decoder = SseDecoder::for_route(route);
    let prefix = concat!(
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{}}}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"正文\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool_1\",\"name\":\"plan_write\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"plan\\\":\"}}\n\n",
    );
    decoder.push(prefix.as_bytes()).unwrap();
    decoder
        .push(b"data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_")
        .unwrap();
    let error = decoder.finish().unwrap_err();
    assert_eq!(error.code, "INCOMPLETE_STREAM");
    assert!(error.message.contains("中断"));
    assert_ne!(error.message, "模型流不是完整 JSON");
}

#[test]
fn malformed_frame_mid_stream_stays_protocol_error() {
    let mut decoder = SseDecoder::default();
    let error = decoder.push(b"data: not-json\n\n").unwrap_err();
    assert_eq!(error.code, "MODEL_PROTOCOL");
    // 错误消息只带定位与规模，不回显帧内容。
    assert!(
        error
            .message
            .starts_with("模型流不是完整 JSON（数据帧 #1，8 字节"),
        "{}",
        error.message
    );
    assert!(!error.message.contains("not-json"), "{}", error.message);
}

#[test]
fn trailing_garbage_on_done_marker_is_located() {
    let mut decoder = SseDecoder::default();
    decoder
        .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n")
        .unwrap();
    let error = decoder.push("data: [DONE] \n\n".as_bytes()).unwrap_err();
    assert_eq!(error.code, "MODEL_PROTOCOL");
    assert!(error.message.contains("数据帧 #2"), "{}", error.message);
}

#[test]
fn malformed_chat_tool_arguments_are_marked_not_fatal() {
    // 部分模型/网关会把工具参数流拼成非法 JSON；这属于单次调用失败，
    // 不应判死整个回合——流正常收尾，坏参数带原始文本交给执行层处理。
    let mut decoder = SseDecoder::default();
    decoder
        .push("data: {\"choices\":[{\"delta\":{\"content\":\"分析完成\"}}]}\n\n".as_bytes())
        .unwrap();
    decoder
        .push(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n")
        .unwrap();
    decoder.push(b"data: [DONE]\n\n").unwrap();
    let result = decoder.finish().unwrap();
    assert_eq!(result.content, "分析完成");
    let call = &result.calls[0];
    assert_eq!(call.name, "read");
    assert_eq!(call.arguments, serde_json::json!({}));
    assert_eq!(call.unparsed_arguments.as_deref(), Some("{\"path\":"));
}

#[test]
fn empty_chat_tool_arguments_mean_no_parameters() {
    let mut decoder = SseDecoder::default();
    decoder
        .push(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"list\",\"arguments\":\"\"}}]}}]}\n\n")
        .unwrap();
    decoder.push(b"data: [DONE]\n\n").unwrap();
    let result = decoder.finish().unwrap();
    assert_eq!(result.calls[0].arguments, serde_json::json!({}));
    assert!(result.calls[0].unparsed_arguments.is_none());
}

#[test]
fn object_chat_tool_arguments_are_taken_verbatim() {
    // 某些聚合网关把 arguments 直接作为对象返回而不是字符串。
    let mut decoder = SseDecoder::default();
    decoder
        .push(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":{\"path\":\"a.txt\"}}}]}}]}\n\n")
        .unwrap();
    decoder.push(b"data: [DONE]\n\n").unwrap();
    let result = decoder.finish().unwrap();
    assert_eq!(result.calls[0].arguments["path"], "a.txt");
    assert!(result.calls[0].unparsed_arguments.is_none());
}

#[test]
fn anthropic_malformed_input_json_is_marked_not_fatal() {
    let route = ModelRoute {
        provider_id: "p".into(),
        api_mode: ApiMode::Anthropic,
        model: "m".into(),
        base_url: "https://example.invalid/api/anthropic".into(),
    };
    let mut decoder = SseDecoder::for_route(route);
    decoder
        .push(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool_1\",\"name\":\"read\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n",
        ).as_bytes())
        .unwrap();
    let result = decoder.finish().unwrap();
    let call = &result.calls[0];
    assert_eq!(call.arguments, serde_json::json!({}));
    assert_eq!(call.unparsed_arguments.as_deref(), Some("{\"path\":"));
}

#[test]
fn responses_malformed_function_arguments_are_marked_not_fatal() {
    let route = ModelRoute {
        provider_id: "p".into(),
        api_mode: ApiMode::Responses,
        model: "m".into(),
        base_url: "https://example.invalid/api/responses".into(),
    };
    let mut decoder = SseDecoder::for_route(route);
    decoder
        .push(concat!(
            "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}],\"usage\":{}}}\n\n",
        ).as_bytes())
        .unwrap();
    let result = decoder.finish().unwrap();
    let call = &result.calls[0];
    assert_eq!(call.arguments, serde_json::json!({}));
    assert_eq!(call.unparsed_arguments.as_deref(), Some("{\"path\":"));
}
