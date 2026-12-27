use std::path::PathBuf;

/// La línea de comandos del conversor se incluye tal cual en `src/cli.rs`. Solo se le quita la
/// documentación de cabecera, que dentro de un módulo no compila.
fn main() {
    let source = PathBuf::from("../converter/src/bin/aceconv.rs");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let text = std::fs::read_to_string(&source).expect("falta converter/src/bin/aceconv.rs");
    let body: Vec<&str> = text.lines().filter(|l| !l.starts_with("//!")).collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("aceconv_cli.rs");
    std::fs::write(out, body.join("\n")).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico").set("ProductName", "AC a EVO").set("FileDescription", "AC a EVO");
        resource.compile().expect("no se pudo incluir el icono");
    }
}
