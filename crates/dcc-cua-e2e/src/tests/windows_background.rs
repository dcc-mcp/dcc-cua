use super::*;
use rstest::rstest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForegroundProbe {
    Guard,
    Target,
    Cleared,
    Unrelated,
}

fn classify_foreground(guard: u64, targets: &[u64], observed: u64) -> ForegroundProbe {
    if observed == 0 {
        ForegroundProbe::Cleared
    } else if observed == guard {
        ForegroundProbe::Guard
    } else if targets.contains(&observed) {
        ForegroundProbe::Target
    } else {
        ForegroundProbe::Unrelated
    }
}

#[rstest]
fn foreground_probe_distinguishes_cleared_from_unrelated_windows() {
    assert_eq!(
        ForegroundProbe::Guard,
        classify_foreground(0x10, &[0x20], 0x10)
    );
    assert_eq!(
        ForegroundProbe::Target,
        classify_foreground(0x10, &[0x20], 0x20)
    );
    assert_eq!(
        ForegroundProbe::Cleared,
        classify_foreground(0x10, &[0x20], 0)
    );
    assert_eq!(
        ForegroundProbe::Unrelated,
        classify_foreground(0x10, &[0x20], 0x30)
    );
}

#[rstest]
#[tokio::test]
async fn windows_endpoint_sessions_deliver_parallel_background_uia_without_raw_input() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    let fixture_path = wpf_fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA WPF fixture is missing: {}",
        fixture_path.display()
    );

    let mut fixture_reaper = ChildReaper::new();
    let mut fixture_pids = Vec::new();
    let mut fixture_state_dirs = Vec::new();
    for _ in 0..2 {
        let (pid, state_dir) = launch_wpf_fixture(&fixture_path, &mut fixture_reaper);
        fixture_pids.push(pid);
        fixture_state_dirs.push(state_dir);
    }

    let (mut clients, endpoint_directory) = start_endpoint_clients(
        &binary,
        &mut fixture_reaper,
        "windows-background-uia-parallel-e2e",
    )
    .await;
    let mut window_targets = Vec::new();
    for (index, pid) in fixture_pids.into_iter().enumerate() {
        let ready = client_request(
            &mut clients[index],
            "wait_for_window",
            json!({
                "query": {"process_id": pid, "on_screen_only": true},
                "timeout_ms": 30_000,
                "interval_ms": 100
            }),
        )
        .await;
        let window = first_window(&ready.value);
        let window_handle = window["window_id"].as_u64().expect("window id");
        eprintln!(
            "provider=dcc-cua runtime={} target_pid={pid} target_hwnd={window_handle}",
            env!("CARGO_PKG_VERSION")
        );
        window_targets.push((
            pid,
            window_handle,
            window["title"].as_str().expect("window title").to_owned(),
            window["app_name"]
                .as_str()
                .expect("window application")
                .to_owned(),
        ));
    }

    let mut sessions = Vec::new();
    for (index, (pid, window_handle, window_title, _)) in window_targets.iter().enumerate() {
        let session_id = "parallel-windows-background-session".to_owned();
        let grant_id = format!("windows-background-uia-grant-{index}");
        let opened = client_request(
            &mut clients[index],
            "open_session",
            json!({
                "session_id": session_id,
                "grant": {
                    "task_grant_id": grant_id,
                    "application_label": "WPF",
                    "process_id": pid,
                    "window_handle": window_handle,
                    "window_title": window_title,
                    "allow_raw_input": false,
                    "allow_session_escalation": false
                }
            }),
        )
        .await;
        windows_fixture_layout::assert_banner_visible(&opened.value);
        sessions.push((
            index,
            session_id,
            grant_id,
            opened.value["window_capability"]
                .as_str()
                .expect("window capability")
                .to_owned(),
            *window_handle,
        ));
    }
    let target_frames =
        windows_fixture_layout::arrange_wpf_frames(&mut clients, &sessions, &window_targets).await;

    // Keep a third
    // disposable fixture foreground while both background clients issue edits.
    let mut guard_reaper = ChildReaper::new();
    let (guard_pid, _guard_dir) = launch_wpf_fixture(&fixture_path, &mut guard_reaper);
    let ready = client_request(
        &mut clients[0],
        "wait_for_window",
        json!({"query": {"process_id": guard_pid, "on_screen_only": true}, "timeout_ms": 30_000}),
    )
    .await;
    let guard_window = first_window(&ready.value)["window_id"].as_u64().unwrap();
    let target_handles = window_targets
        .iter()
        .map(|(_, window_handle, ..)| *window_handle)
        .collect::<Vec<_>>();
    assert!(
        window_targets
            .iter()
            .all(|(pid, hwnd, ..)| *pid != guard_pid && *hwnd != guard_window)
    );
    windows_fixture_layout::cover_targets_with_topmost_guard(guard_window, &target_frames);
    let cursor_position = || {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut point = POINT::default();
        assert_ne!(unsafe { GetCursorPos(&mut point) }, 0);
        (point.x, point.y)
    };
    let mut edits = Vec::new();
    for (index, (client_index, session_id, grant_id, capability, _)) in sessions.iter().enumerate()
    {
        let scope = json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
        });
        let state_path = fixture_state_dirs[index].path().join("state.json");
        wait_for_fixture_file(&state_path, "lbl-counter", "counter=0");
        let client = &mut clients[*client_index];
        let mut request = scope.clone();
        request["max_nodes"] = json!(1_000);
        request["max_depth"] = json!(20);
        let snapshot = client_request(client, "accessibility_snapshot", request).await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        let mut find = scope.clone();
        // DeferredValueTextBox accepts ValuePattern writes even though its value
        // publishes asynchronously. The following assertions verify the full UIA
        // transaction and any foreground restoration after both writes complete.
        find["query"] = json!({"text": "txt-deferred-input", "max_results": 1});
        let found = client_request(client, "find", find).await;
        let input = &found.value["matches"][0];
        assert_eq!(
            input["value_pattern_available"], true,
            "WPF text target must expose ValuePattern: {input}"
        );
        let marker = format!("parallel-background-{index}");
        let mut action = semantic_locator(input);
        action["action"] = json!("set_text");
        action["input_kind"] = json!("semantic");
        action["intent"] = json!("ordinary_edit");
        action["delivery_mode"] = json!("background");
        action["text"] = json!(marker);
        let mut request = scope;
        request["observation_id"] = snapshot.value["observation_id"].clone();
        request["accessibility_state_id"] = snapshot.value["accessibility_state_id"].clone();
        request["action"] = action;
        request["capture_after"] = json!(false);
        edits.push((*client_index, request, marker));
    }
    assert_eq!((edits[0].0, edits[1].0), (0, 1));
    // Focus the disposable guard only after every target observation is ready.
    // This removes fixture startup defocus from the measured concurrent window.
    windows_activation::physically_focus_exact_window(guard_pid, guard_window);
    let guard_binding = windows_activation::foreground_window_binding()
        .expect("foreground binding must be readable before dispatch");
    assert_eq!(
        guard_binding
            .as_ref()
            .map(|binding| (binding.process_id, binding.window_handle)),
        Some((guard_pid, guard_window)),
        "isolated foreground fixture precondition is not established"
    );
    let cursor_before = cursor_position();
    assert_eq!(cursor_position(), cursor_before, "setup moved the cursor");
    let foreground_window = || unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize as u64
    };
    let (
        first,
        second,
        first_foreground_drift,
        first_cursor_drift,
        cleared_foreground,
        unexpected_foreground,
    ) = {
        let (left, right) = clients.split_at_mut(1);
        let started = Instant::now();
        let actions = async {
            tokio::join!(
                tokio::time::timeout(
                    Duration::from_secs(90),
                    left[0].request("execute_action", edits[0].1.clone())
                ),
                tokio::time::timeout(
                    Duration::from_secs(90),
                    right[0].request("execute_action", edits[1].1.clone())
                ),
            )
        };
        tokio::pin!(actions);
        let mut first_foreground_drift = None;
        let mut first_cursor_drift = None;
        let mut cleared_foreground = None;
        let mut unexpected_foreground = None;
        let (first, second) = loop {
            let window = foreground_window();
            let cursor = cursor_position();
            if first_foreground_drift.is_none() && window != guard_window {
                first_foreground_drift = Some((started.elapsed(), window, cursor));
            }
            if first_cursor_drift.is_none() && cursor != cursor_before {
                first_cursor_drift = Some((started.elapsed(), window, cursor));
            }
            match classify_foreground(guard_window, &target_handles, window) {
                ForegroundProbe::Cleared if cleared_foreground.is_none() => {
                    cleared_foreground = Some((started.elapsed(), cursor));
                }
                ForegroundProbe::Unrelated if unexpected_foreground.is_none() => {
                    unexpected_foreground = Some((started.elapsed(), window, cursor));
                }
                _ => {}
            }
            tokio::select! {
                results = &mut actions => break results,
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        };
        (
            first,
            second,
            first_foreground_drift,
            first_cursor_drift,
            cleared_foreground,
            unexpected_foreground,
        )
    };
    let final_state = (foreground_window(), cursor_position());
    let first_result = first
        .as_ref()
        .ok()
        .and_then(|result| result.as_ref().ok())
        .map(|response| &response.value);
    let second_result = second
        .as_ref()
        .ok()
        .and_then(|result| result.as_ref().ok())
        .map(|response| &response.value);
    assert_eq!(
        final_state,
        (guard_window, cursor_before),
        "background actions did not restore the guard before both requests returned: \
         first_foreground_drift={first_foreground_drift:?}, \
         first_cursor_drift={first_cursor_drift:?}, cleared_foreground={cleared_foreground:?}, \
         unexpected_foreground={unexpected_foreground:?}, \
         first_result={first_result:?}, second_result={second_result:?}"
    );
    assert!(
        unexpected_foreground.is_none(),
        "background isolation touched an unrelated window: guard={guard_window:#x} \
         cursor={cursor_before:?}, cleared={cleared_foreground:?}, \
         unexpected={unexpected_foreground:?}, \
         first_result={first_result:?}, second_result={second_result:?}"
    );
    assert!(
        first_cursor_drift.is_none(),
        "background action moved the cursor before completion: \
         cursor={cursor_before:?}, first_cursor_drift={first_cursor_drift:?}, \
         first_foreground_drift={first_foreground_drift:?}, cleared={cleared_foreground:?}, \
         first_result={first_result:?}, second_result={second_result:?}"
    );
    let first = first
        .expect("first background request timed out")
        .expect("first background request failed");
    let second = second
        .expect("second background request timed out")
        .expect("second background request failed");
    let receipts = [first, second];
    let mut restored_count = 0usize;
    for (index, receipt) in receipts.iter().enumerate() {
        eprintln!("background action receipt {index}: {}", receipt.value);
        assert_eq!(
            receipt.value["type"], "action_completed",
            "unexpected background action envelope: {}",
            receipt.value
        );
        assert_eq!(
            receipt.value["status"], "succeeded",
            "background action did not report a successful native result: {}",
            receipt.value
        );
        assert_eq!(receipt.value["success"], true, "{}", receipt.value);
        let evidence = receipt.value["result"]
            .get("windows_uia")
            .filter(|value| value.is_object())
            .unwrap_or_else(|| {
                panic!(
                    "background action receipt omitted windows_uia evidence: {}",
                    receipt.value
                )
            });
        assert_eq!(
            evidence["delivery_mode"], "background",
            "background action receipt: {}",
            receipt.value
        );
        assert_eq!(
            evidence["control"]["process_id"], window_targets[index].0,
            "background receipt bound another process: {evidence}"
        );
        assert_eq!(
            evidence["control"]["automation_id"], "txt-deferred-input",
            "background receipt bound another control: {evidence}"
        );
        assert_eq!(evidence["cursor_moved"], false, "{evidence}");
        assert_eq!(
            evidence["foreground_restore"]["requested"], true,
            "background receipt did not request foreground restoration: {evidence}"
        );
        if evidence["foreground_restore"]["deferred"] == true {
            assert_eq!(
                evidence["foreground_restore"]["status"], "deferred",
                "deferred background receipt omitted deferred status: {evidence}"
            );
            assert!(
                evidence["foreground_restore"].get("success").is_none(),
                "deferred background receipt falsely reported restoration success: {evidence}"
            );
        } else {
            assert_eq!(
                evidence["foreground_restore"]["success"], true,
                "background receipt did not prove foreground restoration: {evidence}"
            );
            restored_count += 1;
        }
        assert!(
            evidence["focus_mutation_attempted"].is_boolean(),
            "background receipt omitted focus mutation evidence: {evidence}"
        );
        assert!(
            evidence["foreground_changed"].is_boolean(),
            "background receipt omitted foreground change evidence: {evidence}"
        );
    }
    for (index, (client_index, session_id, grant_id, capability, _)) in sessions.iter().enumerate()
    {
        let scope = json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
            "max_nodes": 1_000,
            "max_depth": 20,
        });
        let snapshot =
            client_request(&mut clients[*client_index], "accessibility_snapshot", scope).await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        let found = client_request(
            &mut clients[*client_index],
            "find",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "query": {"text": "txt-deferred-input", "max_results": 1}
            }),
        )
        .await;
        let input = &found.value["matches"][0];
        assert_eq!(
            input["value"], edits[index].2,
            "wrong background edit target: {input}"
        );
        wait_for_fixture_file(
            &fixture_state_dirs[index].path().join("state.json"),
            "txt-deferred-input",
            &edits[index].2,
        );
    }
    assert!(
        restored_count >= 1,
        "no overlapping background receipt proved completed foreground restoration"
    );
    windows_activation::assert_exact_foreground_window(guard_pid, guard_window);
    assert_eq!(cursor_position(), cursor_before);
    drop(guard_reaper);
    for (client_index, session_id, ..) in &sessions {
        client_request(
            &mut clients[*client_index],
            "stop_session",
            json!({"session_id": session_id}),
        )
        .await;
    }
    drop(clients);
    drop(fixture_reaper);
    drop(endpoint_directory);
}

pub(super) async fn assert_current_background_observations(
    clients: &mut [HostClient],
    sessions: &[windows_fixture_layout::Session],
    window_targets: &[windows_fixture_layout::WindowTarget],
    fixture_pids: &[u32],
    fixture_state_dirs: &[tempfile::TempDir],
) {
    for (index, (client_index, session_id, grant_id, capability, window_handle)) in
        sessions.iter().enumerate()
    {
        let scope = json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
        });
        let before_focus = client_request(
            &mut clients[*client_index],
            "get_window_state",
            scope.clone(),
        )
        .await;
        let (foreground_process_id, foreground_before) = window_targets
            .iter()
            .find(|(_, candidate, _, _)| candidate != window_handle)
            .map(|(process_id, window_handle, _, _)| (*process_id, *window_handle))
            .expect("controlled competing WPF fixture");

        // Establish the competing foreground before collecting action evidence.
        // The external focus transition can invalidate a previous observation;
        // it is not part of the intended background semantic action.
        windows_activation::physically_focus_exact_window(foreground_process_id, foreground_before);
        let after_focus = client_request(
            &mut clients[*client_index],
            "get_window_state",
            scope.clone(),
        )
        .await;
        assert_eq!(after_focus.value["state"]["foreground"], false);
        eprintln!(
            "background fixture={index} target_foreground_before={} target_foreground_after={}",
            before_focus.value["state"]["foreground"], after_focus.value["state"]["foreground"]
        );
        windows_activation::confirm_resume_after_runner_focus(clients, sessions, *client_index)
            .await;
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );

        let client = &mut clients[*client_index];
        let mut observe = scope.clone();
        observe["max_nodes"] = json!(1_000);
        observe["max_depth"] = json!(20);
        // A second explicit observation supersedes the first even with the
        // foreground held steady, providing a deterministic freshness negative.
        let older = client_request(client, "accessibility_snapshot", observe.clone()).await;
        let snapshot = client_request(client, "accessibility_snapshot", observe).await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        assert!(older.value["observation_id"].is_string());
        assert!(snapshot.value["observation_id"].is_string());
        assert_ne!(
            older.value["observation_id"],
            snapshot.value["observation_id"]
        );
        let mut find = scope.clone();
        find["query"] = json!({"text": "txt-input", "max_results": 1});
        let found = client_request(client, "find", find).await;
        assert_eq!(
            found.value["accessibility_state_id"], snapshot.value["accessibility_state_id"],
            "find must return the state ID of the current observation"
        );
        let input = found.value["matches"]
            .as_array()
            .and_then(|matches| matches.first())
            .expect("WPF UIA input match");
        let target_pid = window_targets
            .iter()
            .find(|(_, handle, _, _)| handle == window_handle)
            .expect("controlled background target")
            .0;
        let launch_index = fixture_pids
            .iter()
            .position(|pid| *pid == target_pid)
            .expect("fixture launch identity");
        let state_path = fixture_state_dirs[launch_index].path().join("state.json");
        wait_for_fixture_file(&state_path, "txt-input", "");

        let expected = format!("windows-background-uia-e2e-{index}");
        let mut action = json!({
            "action": "set_text",
            "input_kind": "semantic",
            "intent": "ordinary_edit",
            "delivery_mode": "background",
            "text": expected
        });
        action.as_object_mut().expect("action object").extend(
            semantic_locator(input)
                .as_object()
                .expect("locator object")
                .clone(),
        );
        let mut stale_action = action.clone();
        stale_action["text"] = json!("stale-observation-must-not-edit");
        let mut stale_request = scope.clone();
        stale_request["observation_id"] = older.value["observation_id"].clone();
        stale_request["accessibility_state_id"] = older.value["accessibility_state_id"].clone();
        stale_request["action"] = stale_action;
        stale_request["capture_after"] = json!(false);
        let refused = tokio::time::timeout(
            Duration::from_secs(90),
            client.request("execute_action", stale_request),
        )
        .await
        .expect("stale request must settle");
        assert!(
            matches!(&refused, Err(HostClientError::Remote { code, message, .. })
                if code == "stale_observation" && message.contains("latest host snapshot")),
            "superseded observation must be refused before dispatch: {refused:?}"
        );
        wait_for_fixture_file(&state_path, "txt-input", "");
        eprintln!(
            "background fixture={index} observation_superseded=true stale_refused=true unchanged=true"
        );
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );

        let mut request = scope;
        request["observation_id"] = snapshot.value["observation_id"].clone();
        request["accessibility_state_id"] = found.value["accessibility_state_id"].clone();
        request["action"] = action;
        request["capture_after"] = json!(false);
        let completed = client_request(client, "execute_action", request).await;
        assert_eq!(completed.value["success"], true);
        windows_activation::assert_exact_foreground_window(
            foreground_process_id,
            foreground_before,
        );
        wait_for_fixture_file(&state_path, "txt-input", &expected);
        let updated = client_request(
            client,
            "accessibility_snapshot",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "max_nodes": 1_000,
                "max_depth": 20
            }),
        )
        .await;
        assert!(
            updated.value["root"]
                .to_string()
                .contains(&format!("windows-background-uia-e2e-{index}")),
            "background UIA post-state is missing: {}",
            updated.value
        );
    }
}
