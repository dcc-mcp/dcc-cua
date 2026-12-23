use super::*;
use rstest::rstest;
#[rstest]
fn a_name_is_never_a_different_key_or_a_modifier() {
    let spec = windows_keyboard_catalog();
    let mut names = std::collections::HashSet::new();
    for binding in spec.modifiers.iter().chain(&spec.keys) {
        for name in std::iter::once(binding.name.as_str()).chain(binding.aliases.iter().copied()) {
            assert!(names.insert(name.to_ascii_lowercase()), "{name}");
            assert_eq!(
                modifier(name).or_else(|| key(name)),
                Some(binding.code),
                "{name}"
            );
        }
    }
    assert_eq!(key("F24"), Some(VK_F24));
    assert!(key("F25").is_none());
    assert!(key("0x5b").is_none());
    assert_ne!(key("enter"), key("numpadenter"));
}

#[rstest]
#[case(VK_LCONTROL, "LCtrl")]
#[case(VK_RCONTROL, "RCtrl")]
#[case(VK_LSHIFT, "LShift")]
#[case(VK_RSHIFT, "RShift")]
#[case(VK_LMENU, "LAlt")]
#[case(VK_RMENU, "RAlt")]
#[case(VK_LWIN, "Win")]
#[case(VK_RWIN, "RWin")]
fn modifier_name_preserves_the_exact_side(#[case] code: u16, #[case] expected: &str) {
    assert_eq!(modifier_name(code), Some(expected));
}

#[rstest]
#[case(VK_CONTROL, "Ctrl")]
#[case(VK_SHIFT, "Shift")]
#[case(VK_MENU, "Alt")]
#[case(VK_LWIN, "Win")]
fn modifier_name_matches_generic_family_codes(#[case] code: u16, #[case] expected: &str) {
    assert_eq!(modifier_name(code), Some(expected));
}

#[rstest]
#[case("CTRL", "ctrl")]
#[case("control", "ctrl")]
#[case("LShift", "shift")]
#[case("rightshift", "shift")]
#[case("LCtrl", "ctrl")]
#[case("rcontrol", "ctrl")]
#[case("LAlt", "alt")]
#[case("altgr", "alt")]
#[case("Win", "win")]
#[case("RWin", "win")]
#[case("meta", "win")]
#[case(" Ctrl ", "ctrl")]
#[case("\tLShift\n", "shift")]
#[case("unknown", "")]
fn timeline_modifier_normalizes_catalog_aliases(#[case] input: &str, #[case] expected: &str) {
    assert_eq!(
        timeline_modifier(input),
        (!expected.is_empty()).then_some(expected)
    );
}
