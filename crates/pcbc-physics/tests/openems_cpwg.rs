//! `coupled_cpwg_against_openems` (commit tier, docs/rust-architecture.md §25.8.2, §25.15.3): every row of
//! `COUPLED_CPWG_ROWS` run again in openEMS (`tools/openems_coupled_cpwg.py`, in openEMS's own interpreter: openEMS is
//! GPL-3 and runs as a separate process, direction §0.4b) gives the recorded Zdiff and eeff. The interpreter is
//! `PCBC_OPENEMS_PY`, else `~/tools/openems/venv/bin/python`; the run goes through the machine lock like any heavy run.

use pcbc_physics::impedance::COUPLED_CPWG_ROWS;
use std::path::PathBuf;
use std::process::Command;

#[test]
#[ignore = "commit tier: openEMS, minutes per row"]
fn coupled_cpwg_against_openems() {
    let py = std::env::var("PCBC_OPENEMS_PY").unwrap_or_else(|_| format!("{}/tools/openems/venv/bin/python", std::env::var("HOME").unwrap()));
    let driver = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/openems_coupled_cpwg.py");
    assert!(!COUPLED_CPWG_ROWS.is_empty());
    for r in COUPLED_CPWG_ROWS {
        let case = serde_json::json!({"w": r.w, "s": r.s, "g": r.g, "h": r.h, "er": r.er, "t": r.t, "f_eval": 1e9, "fmax": 4e9, "res_w": 16});
        let dir = std::env::temp_dir().join(format!("pcbc-openems-cpwg-{}", std::process::id()));
        let out = Command::new(&py).arg("-I").arg(&driver).arg(case.to_string()).arg(&dir).output().expect("openEMS's interpreter runs");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout);
        let last: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        let z = last["zdiff"].as_f64().unwrap();
        let e = last["eps_eff"][0].as_f64().unwrap();
        assert!((z / r.zdiff - 1.0).abs() <= 1e-3, "{r:?}: {z}");
        assert!((e / r.eeff - 1.0).abs() <= 1e-3, "{r:?}: {e}");
    }
}
