//! The published behavioral profile (Story 1.15, part D), generated from the
//! egress registry.
//!
//! This is the Red Gate stub: it has the API the tests call and returns
//! nothing, so each test fails on its assertion and not on a build error.

/// The profile format version. A change to the file's layout bumps it.
pub const PROFILE_VERSION: u32 = 1;

/// The profile text, built from [`crate::ALL`] and [`crate::DELEGATED_INSTALLERS`].
pub fn render_behavioral_profile() -> String {
    String::new()
}
