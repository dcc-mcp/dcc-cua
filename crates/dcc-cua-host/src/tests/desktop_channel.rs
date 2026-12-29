use cua_driver_sdk::TrustedSessionOptions;
use cua_driver_sdk::remote::{
    DRIVER_ENVELOPE_VERSION, DriverChannelCapabilities, DriverEnvelopeChannel,
    DriverRequestEnvelope, DriverResponseEnvelope,
};
use rstest::rstest;
use serde_json::json;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

#[derive(Clone, Default)]
pub(crate) struct MockDesktopEnvelopeChannel;

impl DriverEnvelopeChannel for MockDesktopEnvelopeChannel {
    fn negotiate<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<
        Box<dyn Future<Output = Result<DriverChannelCapabilities, String>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async {
            Ok(DriverChannelCapabilities {
                minimum_envelope_version: DRIVER_ENVELOPE_VERSION,
                maximum_envelope_version: DRIVER_ENVELOPE_VERSION,
                supports_cancellation: true,
            })
        })
    }

    fn exchange<'life0, 'async_trait>(
        &'life0 self,
        request: DriverRequestEnvelope,
    ) -> Pin<Box<dyn Future<Output = Result<DriverResponseEnvelope, String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            // 1x1 transparent PNG
            const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
            let result = match request.name.as_deref() {
                Some("get_desktop_state" | "screenshot") => json!({
                    "content": [
                        {"type": "image", "data": TINY_PNG_B64, "mimeType": "image/png"}
                    ],
                    "structuredContent": {"screen_size": {"width": 1920, "height": 1080}},
                    "isError": false
                }),
                Some("click") => json!({
                    "content": [{"type": "text", "text": "clicked"}],
                    "structuredContent": {"effect": "unverifiable", "route": "global_input"},
                    "isError": false
                }),
                _ => json!({
                    "content": [{"type": "text", "text": "ok"}],
                    "structuredContent": {"success": true},
                    "isError": false
                }),
            };
            Ok(DriverResponseEnvelope {
                envelope_version: DRIVER_ENVELOPE_VERSION,
                request_id: request.request_id,
                ok: true,
                result: Some(result),
                error: None,
                error_code: None,
                completion_known: true,
            })
        })
    }

    fn bind_session<'life0, 'async_trait>(
        &'life0 self,
        _options: TrustedSessionOptions,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Arc<dyn DriverEnvelopeChannel>, String>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(Arc::new(self.clone()) as Arc<dyn DriverEnvelopeChannel>) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }

    fn cancel<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _request_id: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }

    fn authenticated_principal(&self) -> &str {
        "buddy-desktop-test"
    }

    fn connection_generation(&self) -> &str {
        "generation-1"
    }
}

#[rstest]
#[tokio::test]
async fn shared_desktop_channel_negotiates_without_companion_transport() {
    let channel = MockDesktopEnvelopeChannel;
    let caps = channel.negotiate().await.unwrap();
    assert_eq!(caps.minimum_envelope_version, DRIVER_ENVELOPE_VERSION);
    assert_eq!(caps.maximum_envelope_version, DRIVER_ENVELOPE_VERSION);
    assert!(caps.supports_cancellation);
    dcc_cua_core::ComputerUseDriver::from_test_remote_channel(Arc::new(channel)).unwrap();
}
