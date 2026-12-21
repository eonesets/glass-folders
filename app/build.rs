fn main() {
    slint_build::compile("ui/app.slint").expect("slint compile");

    #[cfg(target_os = "windows")]
    {
        let major: u64 = env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap_or(0);
        let minor: u64 = env!("CARGO_PKG_VERSION_MINOR").parse().unwrap_or(0);
        let patch: u64 = env!("CARGO_PKG_VERSION_PATCH").parse().unwrap_or(0);
        let version = (major << 48) | (minor << 32) | (patch << 16);

        let mut res = winresource::WindowsResource::new();
        res.set_icon("icon.ico");
        res.set("ProductName", "Glass Folders");
        res.set("FileDescription", "Phone-style folders for the Windows desktop");
        res.set("CompanyName", "Glass Folders contributors");
        res.set("LegalCopyright", "MIT License");
        res.set("OriginalFilename", "glass-folders.exe");
        res.set("InternalName", "glass-folders");
        res.set_version_info(winresource::VersionInfo::FILEVERSION, version);
        res.set_version_info(winresource::VersionInfo::PRODUCTVERSION, version);
        res.compile().expect("windows resources");
    }
}
