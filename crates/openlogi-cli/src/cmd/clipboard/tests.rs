use std::collections::VecDeque;
use std::future::pending;
use std::sync::{Arc, Mutex};

use openlogi_core::clipboard::{
    ClearScope, ClipKind, ClipSummary, ClipboardError, ClipboardPage, ClipboardRuntimeStatus,
    StorageBacking, TextDirection,
};
use openlogi_ipc::client::ConnectError;
use openlogi_ipc::testing::{Answer, in_memory_agent};
use openlogi_ipc::{AgentRequest, AgentResponse};

use super::*;

type Step = Box<dyn FnOnce(AgentRequest) -> Answer + Send>;

fn summary(id: ClipId, pin_key: Option<char>, title: Option<&str>) -> ClipSummary {
    ClipSummary {
        id,
        kind: ClipKind::Text,
        preview: "secret text".into(),
        direction: TextDirection::Ltr,
        source_app_id: Some("com.example.notes".into()),
        source_app_name: Some("Notes".into()),
        first_copied_ms: 1_000,
        last_copied_ms: 2_000,
        copy_count: 2,
        byte_size: 11,
        pin_key,
        custom_title: title.map(Into::into),
        image_size: None,
        file_count: 0,
        swatch: None,
        thumbnail_path: None,
        preview_matches: Vec::new(),
        title_matches: Vec::new(),
        last_used_ms: None,
    }
}

fn page(items: Vec<ClipSummary>) -> ClipboardPage {
    ClipboardPage {
        total_matches: u32::try_from(items.len()).unwrap(),
        items,
        regex_error: None,
    }
}

fn reply(f: impl FnOnce(AgentRequest) -> AgentResponse + Send + 'static) -> Step {
    Box::new(move |request| {
        let response = f(request);
        Box::pin(async move { Ok(response) })
    })
}

/// Run `cmd` against a scripted agent that answers `steps` in order, and
/// assert every scripted step was consumed.
async fn script(cmd: ClipboardCmd, steps: Vec<Step>) -> (Result<()>, String) {
    let queue = Arc::new(Mutex::new(VecDeque::from(steps)));
    let calls = queue.clone();
    let client = in_memory_agent(
        move |request| calls.lock().unwrap().pop_front().expect("unexpected RPC")(request),
        pending(),
    );
    let mut out = Vec::new();
    let result = execute(cmd, Ok(client), &mut out).await;
    assert!(queue.lock().unwrap().is_empty(), "missing expected RPC");
    (result, String::from_utf8(out).unwrap())
}

fn list_options(show_contents: bool, json: bool) -> ListOptions {
    ListOptions {
        limit: 50,
        show_contents,
        output: OutputArgs { json },
    }
}

fn search_step(expected_query: &'static str, expected_limit: u32, items: Vec<ClipSummary>) -> Step {
    reply(move |request| {
        let AgentRequest::ClipboardSearch {
            query,
            mode,
            offset,
            limit,
        } = request
        else {
            panic!("expected search, got {request:?}");
        };
        assert_eq!(query, expected_query);
        assert_eq!(mode, None);
        assert_eq!(offset, 0);
        assert_eq!(limit, expected_limit);
        AgentResponse::ClipboardSearch(page(items))
    })
}

#[tokio::test]
async fn clipboard_list_hides_previews_and_titles_by_default() {
    let steps = vec![search_step(
        "",
        50,
        vec![summary(7, None, Some("private title"))],
    )];
    let (result, out) = script(ClipboardCmd::List(list_options(false, false)), steps).await;
    result.unwrap();
    assert!(out.contains("Notes"), "{out}");
    assert!(out.contains("pin -"), "{out}");
    assert!(!out.contains("secret text"), "{out}");
    assert!(!out.contains("private title"), "{out}");
}

#[tokio::test]
async fn clipboard_list_shows_contents_with_flag() {
    let steps = vec![search_step(
        "",
        50,
        vec![summary(7, Some('a'), Some("my title"))],
    )];
    let (result, out) = script(ClipboardCmd::List(list_options(true, false)), steps).await;
    result.unwrap();
    assert!(out.contains("secret text"), "{out}");
    assert!(out.contains("my title"), "{out}");
    assert!(out.contains("pin a"), "{out}");
}

#[tokio::test]
async fn clipboard_list_json_nulls_contents_without_flag() {
    let steps = vec![search_step(
        "",
        50,
        vec![summary(7, None, Some("my title"))],
    )];
    let (result, out) = script(ClipboardCmd::List(list_options(false, true)), steps).await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    let item = &value["items"][0];
    assert_eq!(item["id"], 7);
    assert_eq!(item["kind"], "text");
    assert_eq!(item["pinned"], false);
    assert!(item["preview"].is_null(), "{out}");
    assert!(item["custom_title"].is_null(), "{out}");
    assert!(!out.contains("secret text"), "{out}");
}

#[tokio::test]
async fn clipboard_list_json_includes_contents_with_flag() {
    let steps = vec![search_step(
        "",
        50,
        vec![summary(7, Some('b'), Some("my title"))],
    )];
    let (result, out) = script(ClipboardCmd::List(list_options(true, true)), steps).await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    let item = &value["items"][0];
    assert_eq!(item["preview"], "secret text");
    assert_eq!(item["custom_title"], "my title");
    assert_eq!(item["pinned"], true);
    assert_eq!(item["pin_key"], "b");
}

#[tokio::test]
async fn clipboard_search_passes_query_and_limit() {
    let command = ClipboardCmd::Search(SearchArgs {
        query: "invoice".into(),
        options: ListOptions {
            limit: 7,
            show_contents: false,
            output: OutputArgs { json: false },
        },
    });
    let (result, out) = script(command, vec![search_step("invoice", 7, Vec::new())]).await;
    result.unwrap();
    assert!(out.contains("No clipboard items."), "{out}");
}

#[tokio::test]
async fn clipboard_list_without_agent_fails_with_readable_error() {
    let mut out = Vec::new();
    let error = execute(
        ClipboardCmd::List(list_options(false, false)),
        Err(ConnectError::Timeout),
        &mut out,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("running"), "{error}");
    assert!(out.is_empty());
}

#[tokio::test]
async fn clipboard_clear_refuses_without_yes() {
    let command = ClipboardCmd::Clear(ClearArgs {
        yes: false,
        all: false,
        output: OutputArgs { json: false },
    });
    let (result, out) = script(command, Vec::new()).await;
    let error = result.unwrap_err();
    assert!(error.to_string().contains("--yes"), "{error}");
    assert!(out.is_empty());
}

fn clear_step(expected: ClearScope, removed: u32) -> Step {
    reply(move |request| {
        let AgentRequest::ClipboardClear { scope } = request else {
            panic!("expected clear, got {request:?}");
        };
        assert_eq!(scope, expected);
        AgentResponse::ClipboardClear(removed)
    })
}

#[tokio::test]
async fn clipboard_clear_defaults_to_unpinned_only() {
    let command = ClipboardCmd::Clear(ClearArgs {
        yes: true,
        all: false,
        output: OutputArgs { json: true },
    });
    let (result, out) = script(command, vec![clear_step(ClearScope::UnpinnedOnly, 3)]).await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["removed"], 3);
    assert_eq!(value["scope"], "unpinned_only");
}

#[tokio::test]
async fn clipboard_clear_all_includes_pinned() {
    let command = ClipboardCmd::Clear(ClearArgs {
        yes: true,
        all: true,
        output: OutputArgs { json: false },
    });
    let (result, out) = script(command, vec![clear_step(ClearScope::All, 9)]).await;
    result.unwrap();
    assert!(out.contains("removed 9"), "{out}");
}

#[tokio::test]
async fn clipboard_pin_and_unpin_send_pin_state() {
    let pin = ClipboardCmd::Pin(ItemArgs {
        id: 42,
        output: OutputArgs { json: false },
    });
    let pin_step = reply(|request| {
        let AgentRequest::ClipboardPin { id, pinned } = request else {
            panic!("expected pin, got {request:?}");
        };
        assert_eq!((id, pinned), (42, Some(true)));
        AgentResponse::ClipboardPin(Some(Some('c')))
    });
    let (result, out) = script(pin, vec![pin_step]).await;
    result.unwrap();
    assert!(out.contains("pinned item 42 as c"), "{out}");

    let unpin = ClipboardCmd::Unpin(ItemArgs {
        id: 42,
        output: OutputArgs { json: true },
    });
    let unpin_step = reply(|request| {
        let AgentRequest::ClipboardPin { pinned, .. } = request else {
            panic!("expected pin, got {request:?}");
        };
        assert_eq!(pinned, Some(false));
        AgentResponse::ClipboardPin(Some(None))
    });
    let (result, out) = script(unpin, vec![unpin_step]).await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["pinned"], false);
    assert!(value["pin_key"].is_null());
}

#[tokio::test]
async fn clipboard_pin_missing_item_is_an_error() {
    let pin = ClipboardCmd::Pin(ItemArgs {
        id: 42,
        output: OutputArgs { json: false },
    });
    let (result, _) = script(pin, vec![reply(|_| AgentResponse::ClipboardPin(None))]).await;
    assert!(result.unwrap_err().to_string().contains("42"));
}

#[tokio::test]
async fn clipboard_delete_missing_item_is_an_error() {
    let delete = ClipboardCmd::Delete(ItemArgs {
        id: 42,
        output: OutputArgs { json: false },
    });
    let (result, _) = script(
        delete,
        vec![reply(|request| {
            assert!(matches!(request, AgentRequest::ClipboardDelete { id: 42 }));
            AgentResponse::ClipboardDelete(false)
        })],
    )
    .await;
    assert!(result.unwrap_err().to_string().contains("42"));
}

#[tokio::test]
async fn clipboard_copy_reports_agent_error() {
    let copy = ClipboardCmd::Copy(ItemArgs {
        id: 7,
        output: OutputArgs { json: false },
    });
    let (result, _) = script(
        copy,
        vec![reply(|_| {
            AgentResponse::ClipboardChoose(Err(ClipboardError::NotFound(7)))
        })],
    )
    .await;
    assert!(result.unwrap_err().to_string().contains('7'));
}

#[tokio::test]
async fn clipboard_pause_and_resume_send_recording_state() {
    let pause = ClipboardCmd::Pause(OutputArgs { json: true });
    let (result, out) = script(
        pause,
        vec![reply(|request| {
            assert!(matches!(
                request,
                AgentRequest::ClipboardSetPaused { paused: true }
            ));
            AgentResponse::ClipboardSetPaused(())
        })],
    )
    .await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["paused"], true);

    let resume = ClipboardCmd::Resume(OutputArgs { json: false });
    let (result, out) = script(
        resume,
        vec![reply(|request| {
            assert!(matches!(
                request,
                AgentRequest::ClipboardSetPaused { paused: false }
            ));
            AgentResponse::ClipboardSetPaused(())
        })],
    )
    .await;
    result.unwrap();
    assert!(out.contains("resumed"), "{out}");
}

#[tokio::test]
async fn clipboard_status_reports_storage_without_contents() {
    let status = ClipboardRuntimeStatus {
        supported: true,
        enabled: true,
        paused: true,
        storage: StorageBacking::InMemoryKeychainRefused {
            reason: "keychain locked".into(),
        },
        ..ClipboardRuntimeStatus::default()
    };
    let (result, out) = script(
        ClipboardCmd::Status(OutputArgs { json: true }),
        vec![reply(move |request| {
            assert!(matches!(request, AgentRequest::ClipboardStatus {}));
            AgentResponse::ClipboardStatus(status)
        })],
    )
    .await;
    result.unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["paused"], true);
    assert_eq!(
        value["storage"]["InMemoryKeychainRefused"]["reason"],
        "keychain locked"
    );
}

#[tokio::test]
async fn clipboard_status_human_output_lists_state() {
    let (result, out) = script(
        ClipboardCmd::Status(OutputArgs { json: false }),
        vec![reply(|_| {
            AgentResponse::ClipboardStatus(ClipboardRuntimeStatus {
                enabled: true,
                ..ClipboardRuntimeStatus::default()
            })
        })],
    )
    .await;
    result.unwrap();
    assert!(out.contains("enabled: yes"), "{out}");
    assert!(out.contains("paused: no"), "{out}");
}
