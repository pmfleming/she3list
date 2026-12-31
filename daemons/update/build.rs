use std::{env, fs, path::PathBuf};
fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-env-changed=UPDATE_WORKER_CONFIG_FILE");
    let data = if let Ok(path) = env::var("UPDATE_WORKER_CONFIG_FILE") {
        println!("cargo:rerun-if-changed={path}");
        fs::read(path)?
    } else {
        b"{}".to_vec()
    };
    let output = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| std::io::Error::other("Cargo did not set OUT_DIR"))?,
    );
    fs::write(output.join("config.json"), data)?;
    Ok(())
}
