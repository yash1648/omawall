fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let is_linux = target_os == "linux";
    for lib in ["avformat", "avcodec", "avutil", "swresample"] {
        println!("cargo:rustc-link-lib={lib}");
    }
    if is_linux {
        println!("cargo:rustc-link-lib=pulse-simple");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_OS");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let drm_header = if is_linux {
        "#include <libavutil/hwcontext_drm.h>\n"
    } else {
        ""
    };
    let headers = format!(
        "#include <libavcodec/avcodec.h>\n\
         #include <libavformat/avformat.h>\n\
         {drm_header}\
         #include <libavutil/pixdesc.h>\n\
         #include <libavutil/imgutils.h>\n\
         #include <libavutil/opt.h>\n\
         #include <libavutil/display.h>\n\
         #include <libswresample/swresample.h>"
    );
    let mut builder = bindgen::Builder::default()
        .header_contents("av.h", &headers)
        .allowlist_function("av.*")
        .allowlist_function("swr_.*")
        .allowlist_type("AV.*")
        .allowlist_type("SwrContext")
        .allowlist_var("AV.*")
        .generate_comments(false)
        .layout_tests(false);
    if let Some(ffmpeg_dir) = std::env::var_os("FFMPEG_DIR").filter(|s| !s.is_empty()) {
        let root = std::path::PathBuf::from(ffmpeg_dir);
        let include = root.join("include");
        if include.is_dir() {
            builder = builder.clang_arg(format!("-I{}", include.display()));
        }
        let lib = root.join("lib");
        if lib.is_dir() {
            println!("cargo:rustc-link-search=native={}", lib.display());
        }
    }
    builder
        .generate()
        .expect("FFmpeg headers and libclang required")
        .write_to_file(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("av.rs"))
        .unwrap();
}
