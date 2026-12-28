//! 独立导出样例 A/B/C/D 真实 OOXML 成果，供 `scripts/verify-ooxml.py` 或人工 Office 打开复核。
//! 用法：cargo run --example export_samples -- <output_dir>

use std::path::PathBuf;

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .expect("用法: cargo run --example export_samples -- <output_dir>");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..");
    let samples = repo_root.join("samples");
    let db = out_dir.join("_db");
    let artifacts = out_dir.join("artifacts");

    for kind in ["recon_a", "recon_b", "weekly_c", "minutes_d"] {
        let exported =
            enterprise_agent_lib::export_sample_for_qa(&samples, &db, &artifacts, kind)
                .unwrap_or_else(|e| panic!("导出 {kind} 失败: {e}"));
        println!(
            "exported kind={} format={} bytes={} sha256={} path={}",
            exported.kind, exported.format, exported.byte_size, exported.sha256, exported.path
        );
    }
}
