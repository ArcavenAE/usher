//! The published behavioral profile (Story 1.15, part D), generated from the
//! egress registry.
//!
//! The profile is the one list of what usher sends and where. It has two
//! sections: usher's own calls, from [`crate::ALL`], and the runs usher
//! delegates to an installer, from [`crate::DELEGATED_INSTALLERS`]. Nothing
//! here is written by hand, so the list cannot drift from the code; a test
//! compares `docs/behavioral-profile.md` with this output.
//!
//! Regenerate the file with
//! `cargo run -p usher-core --example behavioral_profile > docs/behavioral-profile.md`.

use std::fmt::Write as _;

use crate::egress::{ALL, Class, DELEGATED_INSTALLERS, Method, Place, descriptor};

/// The profile format version. A change to the file's layout bumps it.
pub const PROFILE_VERSION: u32 = 1;

const fn method_word(method: Method) -> &'static str {
    match method {
        Method::Get => "GET",
        Method::Post => "POST",
    }
}

const fn place_word(place: Place) -> &'static str {
    match place {
        Place::Path => "path",
        Place::Header => "header",
        Place::Query => "query",
        Place::Body => "body",
    }
}

const fn class_word(class: Class) -> &'static str {
    match class {
        Class::PersonStarted => "person-started",
        Class::VersionCheck => "version-check",
        Class::Reporting => "reporting",
    }
}

/// The profile text, built from [`crate::ALL`] and [`crate::DELEGATED_INSTALLERS`].
///
/// The text is plain ASCII, the same on every run, and ends with one newline.
pub fn render_behavioral_profile() -> String {
    let mut out = String::new();
    out.push_str("# usher behavioral profile\n\n");
    // Writing to a String cannot fail, so the results are dropped.
    let _ = writeln!(out, "profile-version: {PROFILE_VERSION}\n");
    out.push_str(
        "Generated from the egress registry in usher-core. Do not edit by hand; \
         regenerate it with `cargo run -p usher-core --example behavioral_profile > docs/behavioral-profile.md`.\n\n",
    );

    out.push_str("## Usher's own calls\n");
    for egress in ALL {
        let d = descriptor(*egress);
        let _ = writeln!(out, "\n### {}\n", d.name);
        let _ = writeln!(
            out,
            "- endpoint: {} https://{}{}",
            method_word(d.method),
            d.host,
            d.path
        );
        let _ = writeln!(out, "- purpose: {}", d.purpose);
        let _ = writeln!(out, "- class: {}", class_word(d.class));
        let _ = writeln!(out, "- answer limit: {} bytes", d.max_body_bytes);
        if d.redirect_hosts.is_empty() {
            out.push_str("- redirects: none allowed\n");
        } else {
            let _ = writeln!(out, "- redirects: only to {}", d.redirect_hosts.join(", "));
        }
        out.push_str("- fields sent:\n");
        for field in d.fields {
            let _ = writeln!(
                out,
                "  - {} ({}): {}",
                field.name,
                place_word(field.place),
                field.meaning
            );
        }
    }

    out.push_str("\n## Delegated runs\n\n");
    for installer in DELEGATED_INSTALLERS {
        let _ = writeln!(out, "- {}: {}", installer.name, installer.note);
    }
    out
}
