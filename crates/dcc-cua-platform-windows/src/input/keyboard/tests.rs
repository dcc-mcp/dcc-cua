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
