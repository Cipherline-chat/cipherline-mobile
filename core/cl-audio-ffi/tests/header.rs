//! The C header the Swift side compiles against must declare exactly the `cla_*` functions the crate exports.
use std::collections::BTreeSet;

fn names(text: &str, marker: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        if let Some(i) = line.find(marker) {
            let rest = &line[i + marker.len()..];
            let n: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if n.starts_with("cla_") { out.insert(n); }
        }
    }
    out
}

#[test]
fn header_declares_every_exported_c_function() {
    let src = include_str!("../src/lib.rs");
    let exported = names(src, "extern \"C\" fn ");
    let header = include_str!("../include/cl_audio.h");
    // header declarations look like `float cla_device_gain_db(ClaCtx *ctx);` / `ClaCtx *cla_new(...)`
    let mut declared = BTreeSet::new();
    for line in header.lines() {
        if line.trim_start().starts_with(['/', '*', '#']) { continue; }
        if let Some(p) = line.find("cla_") {
            if line[p..].contains('(') && !line.starts_with(' ') {
                let n: String = line[p..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                declared.insert(n);
            }
        }
    }
    assert!(!exported.is_empty());
    assert_eq!(exported, declared, "cl_audio.h and src/lib.rs disagree");
}

#[test]
fn status_codes_match() {
    let h = include_str!("../include/cl_audio.h");
    for (name, v) in [("CLA_OK", cl_audio_ffi::OK), ("CLA_BYPASS_ARGS", cl_audio_ffi::BYPASS_ARGS), ("CLA_BYPASS_RATE", cl_audio_ffi::BYPASS_RATE), ("CLA_BYPASS_BUSY", cl_audio_ffi::BYPASS_BUSY), ("CLA_BYPASS_FAILED", cl_audio_ffi::BYPASS_FAILED)] {
        assert!(h.contains(&format!("#define {name} {v} ")) || h.contains(&format!("#define {name} {v}\n")), "{name}");
    }
    assert!(h.contains(&format!("#define CLA_STATS_WORDS {}", cl_audio_ffi::STATS_WORDS)));
}
