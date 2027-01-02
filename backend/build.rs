fn main() {
    println!("cargo::rerun-if-env-changed=GATEWAY_RELEASE_TAG");
    let tag = std::env::var("GATEWAY_RELEASE_TAG").unwrap_or_default();
    // The console adds the leading 'v' when rendering the session version.
    let version = match tag.strip_prefix('v').unwrap_or(&tag) {
        "" => env!("CARGO_PKG_VERSION"),
        version => version,
    };
    println!("cargo::rustc-env=GATEWAY_VERSION={version}");

    println!("cargo::rerun-if-changed=../frontend/dist");
    println!("cargo::rustc-check-cfg=cfg(web_assets)");
    if std::path::Path::new("../frontend/dist/index.html").is_file() {
        println!("cargo::rustc-cfg=web_assets");
    } else if std::env::var("PROFILE").as_deref() == Ok("release") {
        panic!("Build the UI first: cd frontend && npm ci && npm run build");
    }
}
