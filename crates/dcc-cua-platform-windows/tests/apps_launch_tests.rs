#![cfg(windows)]

use dcc_cua_platform_windows::{
    extract_windows_exe, launch_via_start_menu, parse_windows_lnk_candidates,
};
use rstest::rstest;

#[rstest]
#[case(
    r#""C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe""#,
    Some(r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe")
)]
#[case(
    r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --profile-directory=Default"#,
    Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
)]
#[case(
    r"C:\Windows\System32\notepad.exe",
    Some(r"C:\Windows\System32\notepad.exe")
)]
#[case(r"C:\Apps\app.exe 参数", Some(r"C:\Apps\app.exe"))]
#[case(
    r"C:\Apps\app.exe --helper=C:\Tools\helper.exe",
    Some(r"C:\Apps\app.exe")
)]
#[case(r"C:\Apps\测试测试a.exe", Some(r"C:\Apps\测试测试a.exe"))]
#[case(r"C:\Apps\测试-launcher.exe", Some(r"C:\Apps\测试-launcher.exe"))]
#[case(
    r"shell:appsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
    None
)]
#[case(r"C:\App\readme.txt", None)]
#[case("", None)]
fn extract_windows_exe_cases(#[case] raw: &str, #[case] expected: Option<&str>) {
    assert_eq!(extract_windows_exe(raw).as_deref(), expected);
}

#[rstest]
fn parse_windows_lnk_candidates_reads_unicode_linkinfo_and_env_block() {
    let mut bytes = vec![0u8; 76];
    bytes[0..4].copy_from_slice(&0x4Cu32.to_le_bytes());
    bytes[20..24].copy_from_slice(&(0x02u32 | 0x80u32).to_le_bytes());

    let target_u16: Vec<u8> =
        r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
    let li_hdr_size = 36u32;
    let li_size = li_hdr_size + target_u16.len() as u32;
    let mut li = vec![0u8; li_hdr_size as usize];
    li[0..4].copy_from_slice(&li_size.to_le_bytes());
    li[4..8].copy_from_slice(&li_hdr_size.to_le_bytes());
    li[8..12].copy_from_slice(&1u32.to_le_bytes());
    li[28..32].copy_from_slice(&li_hdr_size.to_le_bytes());
    bytes.extend_from_slice(&li);
    bytes.extend_from_slice(&target_u16);

    let mut env_blk = vec![0u8; 788];
    env_blk[0..4].copy_from_slice(&788u32.to_le_bytes());
    env_blk[4..8].copy_from_slice(&0xA000_0001u32.to_le_bytes());
    let env_u16: Vec<u8> = r"C:\Windows\System32\mstsc.exe"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    env_blk[268..268 + env_u16.len()].copy_from_slice(&env_u16);
    bytes.extend_from_slice(&env_blk);
    bytes.extend_from_slice(&0u32.to_le_bytes());

    let cands = parse_windows_lnk_candidates(&bytes, None);
    assert_eq!(
        cands.first().map(String::as_str),
        Some(r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe")
    );
    assert!(cands.iter().any(|c| c == r"C:\Windows\System32\mstsc.exe"));
}

#[rstest]
fn parse_windows_lnk_candidates_skips_linkinfo_when_force_no_link_info_is_set() {
    let mut bytes = vec![0u8; 76];
    bytes[0..4].copy_from_slice(&0x4Cu32.to_le_bytes());
    bytes[20..24].copy_from_slice(&(0x02u32 | 0x80u32 | 0x100u32).to_le_bytes());

    let target_u16: Vec<u8> =
        r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
    let li_hdr_size = 36u32;
    let li_size = li_hdr_size + target_u16.len() as u32;
    let mut li = vec![0u8; li_hdr_size as usize];
    li[0..4].copy_from_slice(&li_size.to_le_bytes());
    li[4..8].copy_from_slice(&li_hdr_size.to_le_bytes());
    li[8..12].copy_from_slice(&1u32.to_le_bytes());
    li[28..32].copy_from_slice(&li_hdr_size.to_le_bytes());
    bytes.extend_from_slice(&li);
    bytes.extend_from_slice(&target_u16);

    let mut env_blk = vec![0u8; 788];
    env_blk[0..4].copy_from_slice(&788u32.to_le_bytes());
    env_blk[4..8].copy_from_slice(&0xA000_0001u32.to_le_bytes());
    let env_u16: Vec<u8> = r"C:\Windows\System32\mstsc.exe"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    env_blk[268..268 + env_u16.len()].copy_from_slice(&env_u16);
    bytes.extend_from_slice(&env_blk);
    bytes.extend_from_slice(&0u32.to_le_bytes());

    let cands = parse_windows_lnk_candidates(&bytes, None);
    assert_eq!(cands, vec![r"C:\Windows\System32\mstsc.exe".to_owned()]);
}

#[rstest]
fn parse_windows_lnk_candidates_skips_env_block_when_disable_link_path_tracking_is_set() {
    let mut bytes = vec![0u8; 76];
    bytes[0..4].copy_from_slice(&0x4Cu32.to_le_bytes());
    bytes[20..24].copy_from_slice(&(0x02u32 | 0x80u32 | 0x0010_0000u32).to_le_bytes());

    let target_u16: Vec<u8> =
        r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
    let li_hdr_size = 36u32;
    let li_size = li_hdr_size + target_u16.len() as u32;
    let mut li = vec![0u8; li_hdr_size as usize];
    li[0..4].copy_from_slice(&li_size.to_le_bytes());
    li[4..8].copy_from_slice(&li_hdr_size.to_le_bytes());
    li[8..12].copy_from_slice(&1u32.to_le_bytes());
    li[28..32].copy_from_slice(&li_hdr_size.to_le_bytes());
    bytes.extend_from_slice(&li);
    bytes.extend_from_slice(&target_u16);

    let mut env_blk = vec![0u8; 788];
    env_blk[0..4].copy_from_slice(&788u32.to_le_bytes());
    env_blk[4..8].copy_from_slice(&0xA000_0001u32.to_le_bytes());
    let env_u16: Vec<u8> = r"C:\Windows\System32\mstsc.exe"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    env_blk[268..268 + env_u16.len()].copy_from_slice(&env_u16);
    bytes.extend_from_slice(&env_blk);
    bytes.extend_from_slice(&0u32.to_le_bytes());

    let cands = parse_windows_lnk_candidates(&bytes, None);
    assert_eq!(
        cands,
        vec![r"C:\Program Files\Blender Foundation\Blender 5.2\blender-launcher.exe".to_owned()]
    );
}

#[rstest]
#[case("")]
#[case("   ")]
#[case("Blender\ncalc")]
fn start_menu_launcher_rejects_invalid_queries(#[case] query: &str) {
    assert!(launch_via_start_menu(query, 2_000).is_err());
}

#[rstest]
fn start_menu_launcher_rejects_oversized_query() {
    assert!(launch_via_start_menu(&"a".repeat(80), 2_000).is_err());
}
