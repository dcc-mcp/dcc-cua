use super::*;
use rstest::rstest;
use std::cell::Cell;

#[rstest]
fn unicode_encoder_maps_ascii_cjk_emoji_newlines_and_tabs() {
    let events = encode_unicode_typing_events("Hi\r\n中\t🚀").unwrap();
    let mut emoji_units = [0u16; 2];
    let emoji_slice = '🚀'.encode_utf16(&mut emoji_units);
    assert_eq!(emoji_slice.len(), 2);

    let expected = vec![
        UnicodeTypingEvent::Unicode('H' as u16, false),
        UnicodeTypingEvent::Unicode('H' as u16, true),
        UnicodeTypingEvent::Unicode('i' as u16, false),
        UnicodeTypingEvent::Unicode('i' as u16, true),
        UnicodeTypingEvent::VirtualKey(VK_RETURN_CODE, false),
        UnicodeTypingEvent::VirtualKey(VK_RETURN_CODE, true),
        UnicodeTypingEvent::Unicode('中' as u16, false),
        UnicodeTypingEvent::Unicode('中' as u16, true),
        UnicodeTypingEvent::VirtualKey(VK_TAB_CODE, false),
        UnicodeTypingEvent::VirtualKey(VK_TAB_CODE, true),
        UnicodeTypingEvent::Unicode(emoji_slice[0], false),
        UnicodeTypingEvent::Unicode(emoji_slice[0], true),
        UnicodeTypingEvent::Unicode(emoji_slice[1], false),
        UnicodeTypingEvent::Unicode(emoji_slice[1], true),
    ];
    assert_eq!(events, expected);
}

#[rstest]
#[case("", "empty")]
#[case("too_long", "exceeds maximum")]
fn unicode_encoder_rejects_empty_and_oversized_text(
    #[case] input: &str,
    #[case] expected_fragment: &str,
) {
    let owned = if input == "too_long" {
        "a".repeat(4097)
    } else {
        input.to_owned()
    };
    let error = encode_unicode_typing_events(&owned).unwrap_err();
    match error {
        UnicodeTypingError::InvalidRequest(message) => {
            assert!(
                message.contains(expected_fragment),
                "unexpected message: {message}"
            );
        }
        other => panic!("expected InvalidRequest, got {other:?}"),
    }
}

#[rstest]
fn mid_typing_focus_loss_aborts_remaining_chunks_without_extra_input() {
    let checks = Cell::new(0usize);
    let mut delivered_batches = Vec::new();
    let result = send_guarded_unicode_chunks(
        "abcdef",
        2,
        0x1001,
        || {
            let count = checks.get() + 1;
            checks.set(count);
            if count >= 3 { Err(0x2002) } else { Ok(()) }
        },
        |events| {
            delivered_batches.push(events.len());
            Ok(events.len() as u32)
        },
    );

    assert_eq!(
        result.unwrap_err(),
        UnicodeTypingError::FocusLost {
            sent_chars: 4,
            remaining_chars: 2,
            expected_window_handle: 0x1001,
            current_foreground_window_handle: 0x2002,
        }
    );
    assert_eq!(delivered_batches, vec![4, 4]);
}

#[rstest]
fn guarded_chunk_delivery_reports_exact_counts_when_focus_stays_bound() {
    let outcome = send_guarded_unicode_chunks(
        "line1\r\nline2",
        4,
        0x1001,
        || Ok(()),
        |events| Ok(events.len() as u32),
    )
    .unwrap();

    assert_eq!(
        outcome,
        UnicodeTypingOutcome {
            chars_requested: 11,
            chars_sent: 11,
            chunks_sent: 3,
            events_inserted: 22,
        }
    );
}

#[rstest]
#[case(0x200, 0x100, 0, true)]
#[case(0x200, 0x100, 1, true)]
#[case(0, 0x100, 0, true)]
#[case(0x100, 0x100, 1, false)]
#[case(0x100, 0, 0, false)]
fn alt_tap_retry_predicate_only_triggers_when_foreground_differs_from_valid_target(
    #[case] current_fg: usize,
    #[case] expected_hwnd: usize,
    #[case] api_return: i32,
    #[case] should_retry: bool,
) {
    assert_eq!(
        should_retry_with_alt_tap(current_fg, expected_hwnd, api_return),
        should_retry
    );
}
