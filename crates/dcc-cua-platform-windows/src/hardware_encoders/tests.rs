use rstest::rstest;

use super::*;

#[rstest]
#[case("NVIDIA H.264 Encoder MFT", HardwareEncoderVendor::NvidiaNvenc)]
#[case(
    "Intel® Quick Sync Video H.264 Encoder MFT",
    HardwareEncoderVendor::IntelQuickSync
)]
#[case("AMD h264 Hardware MFT Encoder", HardwareEncoderVendor::AmdAmf)]
#[case("Qualcomm Video Encoder", HardwareEncoderVendor::Qualcomm)]
#[case("Generic Software MFT", HardwareEncoderVendor::Unknown)]
fn vendor_classification_identifies_gpu_families(
    #[case] name: &str,
    #[case] expected: HardwareEncoderVendor,
) {
    assert_eq!(classify_encoder_vendor(name), expected);
}

#[rstest]
fn preferred_encoder_prioritizes_nvenc_over_qsv_and_amf() {
    let list = vec![
        HardwareEncoderInfo {
            codec: HardwareVideoCodec::H264,
            friendly_name: "AMD h264 Hardware MFT Encoder".into(),
            clsid: None,
            vendor: HardwareEncoderVendor::AmdAmf,
            accepts_nv12: true,
        },
        HardwareEncoderInfo {
            codec: HardwareVideoCodec::H264,
            friendly_name: "NVIDIA H.264 Encoder MFT".into(),
            clsid: None,
            vendor: HardwareEncoderVendor::NvidiaNvenc,
            accepts_nv12: true,
        },
        HardwareEncoderInfo {
            codec: HardwareVideoCodec::Hevc,
            friendly_name: "Intel QuickSync HEVC Encoder".into(),
            clsid: None,
            vendor: HardwareEncoderVendor::IntelQuickSync,
            accepts_nv12: true,
        },
    ];
    let h264 = select_preferred_encoder(&list, HardwareVideoCodec::H264).unwrap();
    assert_eq!(h264.vendor, HardwareEncoderVendor::NvidiaNvenc);
    let hevc = select_preferred_encoder(&list, HardwareVideoCodec::Hevc).unwrap();
    assert_eq!(hevc.vendor, HardwareEncoderVendor::IntelQuickSync);
}

#[rstest]
fn enumerate_hardware_encoders_succeeds_without_panicking() {
    let inventory = enumerate_hardware_encoders();
    assert!(inventory.media_foundation_available);
    assert!(inventory.error.is_none());
}
