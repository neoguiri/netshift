//! Ressources Windows de l'exécutable : icône, manifeste (DPI, contrôles communs) et informations de version.
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/netshift.ico");
    println!("cargo:rerun-if-changed=resources/netshift.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let esc = |p: &str| Path::new(&root).join(p).display().to_string().replace('\\', "/");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<u32> = version.split(['.', '-']).filter_map(|s| s.parse().ok()).take(3).collect();
    nums.resize(4, 0);
    let commas = nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "NetShift"
      VALUE "FileDescription", "NetShift - gestionnaire de configurations reseau"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "NetShift"
      VALUE "OriginalFilename", "NetShift.exe"
      VALUE "ProductName", "NetShift"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "MIT License"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = esc("assets/netshift.ico"),
        manifest = esc("resources/netshift.manifest"),
    );
    let out = std::env::var("OUT_DIR").unwrap();
    let rc_path = Path::new(&out).join("netshift.rc");
    std::fs::write(&rc_path, rc).expect("écriture du .rc");
    // Sans compilateur de ressources (rc.exe), l'exécutable fonctionne quand même : simple avertissement.
    if let Err(e) = embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=ressources Windows non intégrées : {e}");
    }
}
