fn main() {
    println!("cargo::rerun-if-changed=../frontend/dist");
    println!("cargo::rustc-check-cfg=cfg(web_assets)");
    if std::path::Path::new("../frontend/dist/index.html").is_file() {
        println!("cargo::rustc-cfg=web_assets");
    } else if std::env::var("PROFILE").as_deref() == Ok("release") {
        panic!("Build the UI first: cd frontend && npm ci && npm run build");
    }
}
