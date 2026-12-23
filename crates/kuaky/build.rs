//! En Windows, `kuaky.exe` lleva dentro su ícono (barra de tareas, Explorador) y su nombre.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/kuaky.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    let env = |name: &str| std::env::var(name).unwrap();
    let version = env("CARGO_PKG_VERSION");
    let numbers = format!("{},0", version.replace('.', ","));
    let icon = format!("{}/../../assets/icon/kuaky.ico", env("CARGO_MANIFEST_DIR")).replace('\\', "/");
    // GPUI busca el ícono de la ventana en el recurso 1.
    let resources = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "kuaky"
      VALUE "FileDescription", "kuaky"
      VALUE "ProductName", "kuaky"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let file = std::path::Path::new(&env("OUT_DIR")).join("kuaky.rc");
    std::fs::write(&file, resources).unwrap();
    embed_resource::compile(&file, embed_resource::NONE).manifest_required().unwrap();
}
