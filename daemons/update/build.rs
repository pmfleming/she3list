use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-env-changed=UPDATE_WORKER_CONFIG_FILE");
    let data = if let Ok(path) = env::var("UPDATE_WORKER_CONFIG_FILE") {
        println!("cargo:rerun-if-changed={path}");
        fs::read(path).expect("read immutable worker configuration")
    } else {
        b"{}".to_vec()
    };
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("config.json"),
        data,
    )
    .unwrap();
}
