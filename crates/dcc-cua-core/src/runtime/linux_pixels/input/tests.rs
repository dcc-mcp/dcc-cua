use super::*;
use rstest::rstest;
use x11rb::rust_connection::Stream as _;

#[ignore = "requires a private Xvfb server"]
#[rstest]
fn linux_pixels_native_expired_fence_releases_its_grab() {
    let (owner, _) = transport::connect().unwrap();
    let owner = Arc::new(owner);
    let (peer, _) = transport::connect().unwrap();
    let fence = DispatchFence::acquire(&owner).unwrap();
    std::thread::sleep(transport::OPERATION_TIMEOUT + Duration::from_millis(10));
    drop(fence);
    assert!(owner.stream().write(&[], &mut Vec::new()).is_err());
    peer.stream().renew();
    peer.get_input_focus().unwrap().reply().unwrap();
    owner.stream().renew();
    owner.get_input_focus().unwrap().reply().unwrap();
}

#[ignore = "requires a private Xvfb server"]
#[rstest]
fn linux_pixels_native_explicit_fence_release_returns_an_error() {
    let (owner, _) = transport::connect().unwrap();
    let owner = Arc::new(owner);
    let (peer, _) = transport::connect().unwrap();
    let fence = DispatchFence::acquire(&owner).unwrap();
    owner.stream().disconnect();
    assert!(fence.release().is_err());
    peer.stream().renew();
    peer.get_input_focus().unwrap().reply().unwrap();
}
