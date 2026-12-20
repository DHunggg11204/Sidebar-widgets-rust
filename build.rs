fn main() {
    // Nhúng biểu tượng (id 100), manifest và thông tin phiên bản từ app.rc
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    let _ = embed_resource::compile("app.rc", embed_resource::NONE);
}
