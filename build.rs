fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=assets/filiroh.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/filiroh.ico")
            .set_language(0x040c)
            .set("ProductName", "Filiroh")
            .set("FileDescription", "Filiroh")
            .set("OriginalFilename", "Filiroh.exe")
            .compile()?;
    }
    Ok(())
}
