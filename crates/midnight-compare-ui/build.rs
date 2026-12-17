#[path = "../midnight-ui-bindings/build/arms.rs"]
mod arms;
#[path = "../midnight-ui-bindings/build/partition.rs"]
mod partition;
#[path = "../midnight-ui-bindings/build/source.rs"]
mod source;
#[path = "../midnight-ui-bindings/build/tooltip.rs"]
mod tooltip;

// As the main UI's bindings track it: the style is always Fluent, so not `SLINT_STYLE`.
const SLINT_ENVIRONMENT: [&str; 8] = [
    "SLINT_FONT_SIZES",
    "SLINT_SCALE_FACTOR",
    "SLINT_ASSET_SECTION",
    "SLINT_EMBED_RESOURCES",
    "SLINT_EMIT_DEBUG_INFO",
    "SLINT_LIVE_PREVIEW",
    "SLINT_BUNDLE_TRANSLATIONS",
    "SLINT_COMPILER_DENY_WARNINGS",
];

fn main() {
    let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let input = manifest.join("ui/comparator.slint");
    let output =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("comparator.rs");
    // Reuse the pinned structural adapter and compile once, with the same Cargo
    // input/resource/environment tracking as the main UI's generated bindings.
    let dependencies = tooltip::compile(&input, &output).unwrap_or_else(|error| panic!("{error}"));
    for dependency in dependencies {
        println!("cargo:rerun-if-changed={}", dependency.display());
    }
    for variable in SLINT_ENVIRONMENT {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    println!(
        "cargo:rustc-env=SLINT_INCLUDE_GENERATED={}",
        output.display()
    );
}
