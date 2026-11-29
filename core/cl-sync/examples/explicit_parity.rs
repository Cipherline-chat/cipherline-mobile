//! DEV TOOL (not shipped): score parity between this core and the desktop's shipped classifier.
//!
//!   cargo run --release -p cl-sync --example explicit_parity -- <dump dir> <desktop harness output>
//!
//! `<dump dir>` comes from the scratch Chrome dump script (the exact 224x224 RGB tensor desktop builds per file, plus manifest.json
//! naming the source files); `<desktop harness output>` is apps/desktop/harness/explicit-eval.mjs patched to print every file's full
//! scores as `JSON\t{...}` lines. Prints per file: desktop scores, core scores (full pipeline from the file), model-only scores on
//! Chrome's own tensor, and the label / refusal verdicts; then per resampling filter the pixel error vs Chrome and the max score
//! delta. Image content is never printed: names and numbers only.
use cl_sync::explicit::{self, model::Model, prep, Filter, Scores};
use serde_json::Value;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let man: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(format!("{}/manifest.json", a[1])).unwrap()).unwrap();
    let mut desk = std::collections::HashMap::new();
    for l in std::fs::read_to_string(&a[2]).unwrap().lines() {
        if let Some(j) = l.strip_prefix("JSON\t") {
            let v: Value = serde_json::from_str(j).unwrap();
            let sc = &v["scores"];
            let arr: Vec<f32> = ["Drawing", "Hentai", "Neutral", "Porn", "Sexy"].iter().map(|k| sc[k].as_f64().unwrap_or(f64::NAN) as f32).collect();
            desk.insert(v["file"].as_str().unwrap().to_owned(), (v["folder"].as_str().unwrap().to_owned(), arr));
        }
    }
    let m = Model::load().unwrap();
    let filters = [Filter::Skia, Filter::Box, Filter::Triangle, Filter::CatmullRom, Filter::Mitchell, Filter::Lanczos3];
    let mut px_err = vec![0f64; filters.len()];
    let mut max_d = vec![0f32; filters.len()];
    let mut mean_d = vec![0f64; filters.len()];
    let mut model_only_max = 0f32;
    let mut n = 0usize;
    let mut disagree = vec![0usize; filters.len()];
    let mut rows = vec![];
    let mut verdict_counts = std::collections::BTreeMap::new();
    for e in &man {
        let path = e["file"].as_str().unwrap();
        let base = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
        let Some((folder, d)) = desk.get(&base) else { continue };
        let dumped = std::fs::read(format!("{}/{}.rgb", a[1], e["i"])).unwrap();
        let mo = m.predict(&dumped).unwrap();
        let md = mo.iter().zip(d).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        model_only_max = model_only_max.max(md);
        let bytes = std::fs::read(path).unwrap();
        let frames = prep::sample_frames(&bytes).expect("decodes");
        let dsc = Scores::from_array(d).unwrap();
        for (fi, f) in filters.iter().enumerate() {
            let inp = prep::to_input(&frames[0], *f);
            px_err[fi] += inp.iter().zip(&dumped).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / inp.len() as f64;
            let sc: Vec<Scores> = frames.iter().map(|fr| Scores::from_array(&m.predict(&prep::to_input(fr, *f)).unwrap()).unwrap()).collect();
            let sc = explicit::worst_frame(&sc).unwrap();
            let dd = sc.as_array().iter().zip(d).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
            max_d[fi] = max_d[fi].max(dd);
            mean_d[fi] += dd as f64;
            let same = explicit::label_for(Some(sc)) == explicit::label_for(Some(dsc)) && explicit::shared_refused(Some(sc)) == explicit::shared_refused(Some(dsc));
            if !same { disagree[fi] += 1; }
            if *f == Filter::DEFAULT {
                let lab = |s: Scores| explicit::label_for(Some(s)).map(|l| l.as_str()).unwrap_or("none");
                rows.push(format!("{folder}\t{base}\tdesktop P+H={:.4} S={:.4} {}{}\tcore P+H={:.4} S={:.4} {}{}\tmaxdelta={dd:.4}\tmodel-only maxdelta={md:.2e}",
                    dsc.core_mass(), dsc.sexy, lab(dsc), if explicit::shared_refused(Some(dsc)) { " refuse" } else { "" },
                    sc.core_mass(), sc.sexy, lab(sc), if explicit::shared_refused(Some(sc)) { " refuse" } else { "" }));
                let std_hit = explicit::label_for(Some(sc)) == Some(explicit::Label::Explicit);
                let strict_hit = explicit::label_for(Some(sc)).is_some();
                let refuse = explicit::shared_refused(Some(sc));
                let c = verdict_counts.entry(folder.clone()).or_insert([0usize; 4]);
                c[0] += 1; c[1] += std_hit as usize; c[2] += strict_hit as usize; c[3] += refuse as usize;
            }
        }
        n += 1;
    }
    for r in &rows { println!("{r}"); }
    println!("# files compared: {n}");
    println!("# model only (Chrome's own 224x224 tensor -> this core's model) vs desktop: max abs score delta {model_only_max:.3e}");
    for (fi, f) in filters.iter().enumerate() {
        println!("# filter {:<10} pixel MAE vs Chrome {:.3}  score delta max {:.4} mean {:.4}  verdict disagreements {}{}", format!("{f:?}"), px_err[fi] / n as f64, max_d[fi], mean_d[fi] / n as f64, disagree[fi], if *f == Filter::DEFAULT { "  <- shipped" } else { "" });
    }
    for (folder, c) in &verdict_counts {
        println!("# core verdicts {folder}: files {} | Standard (explicit) {} | Strict (explicit or suggestive) {} | shared refuse {}", c[0], c[1], c[2], c[3]);
    }
}
