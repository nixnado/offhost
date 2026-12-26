fn main() {
    #[cfg(feature = "ring")]
    let _ = ring::digest::digest(&ring::digest::SHA256, b"check");
    #[cfg(feature = "zstd")]
    let _ = zstd::bulk::compress(b"check", 1).unwrap();

    // Each platform must report its own location, even with both dependencies.
    #[cfg(all(feature = "broken", target_os = "linux"))]
    let _: u32 = "linux";
    #[cfg(all(feature = "broken", target_os = "windows"))]
    let _: u32 = "windows";
    #[cfg(all(feature = "broken", target_os = "macos"))]
    let _: u32 = "macos";
}
