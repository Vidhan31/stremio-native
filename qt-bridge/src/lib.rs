//! CXX FFI bridge between the Rust core and the Qt QML frontend.

#[expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "cxx::bridge macro generates FFI shims containing multiple unsafe calls"
)]
mod bridge_impl {
    #[cxx::bridge(namespace = "stremio::bridge")]
    pub(crate) mod ffi {
        /// Basic runtime metadata returned from Rust to verify the CXX bridge.
        #[derive(Debug, Clone, PartialEq, Eq)]
        struct BridgeInfo {
            /// Crate version of the bridge.
            version: String,
            /// Target OS and architecture reported by Rust.
            target: String,
            /// Human-readable status message.
            greeting: String,
        }

        extern "Rust" {
            /// Returns static metadata from Rust to verify the CXX connection.
            fn bridge_info() -> BridgeInfo;

            /// Echoes a message from C++/QML through Rust to confirm round-trip calls.
            fn ping(message: &str) -> String;
        }
    }

    pub(super) fn bridge_info() -> ffi::BridgeInfo {
        ffi::BridgeInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            target: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            greeting: "Connected to Rust via CXX".to_owned(),
        }
    }

    pub(super) fn ping(message: &str) -> String {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            "Rust pong (empty message)".to_owned()
        } else {
            format!("Rust pong: {trimmed}")
        }
    }
}

pub use bridge_impl::ffi::BridgeInfo;

#[cfg(test)]
mod tests {
    use super::bridge_impl::{bridge_info, ping};

    #[test]
    fn bridge_info_reports_crate_version_and_target() {
        let info = bridge_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert_ne!(info.target, "");
        assert!(info.greeting.contains("CXX"));
    }

    #[test]
    fn ping_echoes_trimmed_message_and_handles_blank_input() {
        assert_eq!(ping("  hello qt  "), "Rust pong: hello qt");
        assert_eq!(ping("   "), "Rust pong (empty message)");
    }
}
