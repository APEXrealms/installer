use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=../launcher/public/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        let mut res = winresource::WindowsResource::new();
        let local_icon = Path::new("assets/icon.ico");
        let fallback_icon = Path::new("../launcher/public/icon.ico");
        if local_icon.exists() {
            res.set_icon(local_icon.to_str().unwrap());
        } else if fallback_icon.exists() {
            res.set_icon(fallback_icon.to_str().unwrap());
        }
        res.set("ProductName", "APEXrealms Web Installer");
        res.set("FileDescription", "APEXrealms Official Lightweight Installer");
        res.set("CompanyName", "APEXrealms Studios");
        res.set("LegalCopyright", "Copyright (C) 2026 APEXrealms Studios");
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2,System</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#,
        );
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource compile skipped: {e}");
        }
    }
}
