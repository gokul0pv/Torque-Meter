//! Compiles the Slint interface and, on Windows, embeds the icon and manifest resources.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Flex.SmartTorqueMeter" version="1.0.0.0" />
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*" />
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/app.ico");
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-light".into())
        // the tests find the buttons and boxes by it; the release does not carry it
        .with_debug_info(env::var("PROFILE").as_deref() != Ok("release"));
    slint_build::compile_with_config("slint/app.slint", config).expect("Slint interface");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let ico = root.join("assets").join("app.ico");
        if let Ok(bytes) = fs::read(&ico) {
            let res = out.join("studio.res");
            fs::write(&res, resources(&bytes)).unwrap();
            if !link_resources(&res, &out) {
                println!("cargo:warning=windows resources were not embedded (windres missing)");
            }
        }
    }
}

fn link_resources(res: &Path, out: &Path) -> bool {
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        // link.exe takes .res files directly
        println!("cargo:rustc-link-arg-bins={}", res.display());
        return true;
    }
    let obj = out.join("studio_res.o");
    let ok = Command::new("windres")
        .args(["-J", "res", "-O", "coff", "-i"]).arg(res).arg("-o").arg(&obj)
        .status().map(|s| s.success()).unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    }
    ok
}

fn push_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn push_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// One entry of a 32-bit .res file with numeric type and name.
fn entry(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    let mut header = Vec::new();
    push_u32(&mut header, data.len() as u32);
    push_u32(&mut header, 32);
    push_u16(&mut header, 0xFFFF);
    push_u16(&mut header, kind);
    push_u16(&mut header, 0xFFFF);
    push_u16(&mut header, id);
    push_u32(&mut header, 0); // data version
    push_u16(&mut header, flags);
    push_u16(&mut header, 0x0409); // en-US
    push_u32(&mut header, 0);
    push_u32(&mut header, 0);
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn resources(ico: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // the empty first entry every .res file starts with
    out.extend_from_slice(&[0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend_from_slice(&[0u8; 16]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut group = Vec::new();
    push_u16(&mut group, 0);
    push_u16(&mut group, 1);
    push_u16(&mut group, count as u16);
    for i in 0..count {
        let e = &ico[6 + 16 * i..6 + 16 * (i + 1)];
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let offset = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        entry(&mut out, 3, (i + 1) as u16, 0x1010, &ico[offset..offset + size]);
        group.extend_from_slice(&e[..12]);
        push_u16(&mut group, (i + 1) as u16);
    }
    entry(&mut out, 14, 1, 0x1030, &group);
    entry(&mut out, 24, 1, 0x0030, MANIFEST.as_bytes());
    out
}
