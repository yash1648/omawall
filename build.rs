fn main() {
    for lib in ["avformat", "avcodec", "avutil"] {
        println!("cargo:rustc-link-lib={lib}");
    }
    println!("cargo:rerun-if-changed=build.rs");
    bindgen::Builder::default()
        .header_contents("av.h", "#include <libavcodec/avcodec.h>\n#include <libavformat/avformat.h>\n#include <libavutil/hwcontext_drm.h>\n#include <libavutil/pixdesc.h>\n#include <libavutil/imgutils.h>\n#include <libavutil/opt.h>\n#include <libavutil/display.h>")
        .allowlist_function("av.*")
        .allowlist_type("AV.*")
        .allowlist_var("AV.*")
        .generate_comments(false)
        .layout_tests(false)
        .generate().expect("FFmpeg headers and libclang required")
        .write_to_file(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("av.rs")).unwrap();
}
