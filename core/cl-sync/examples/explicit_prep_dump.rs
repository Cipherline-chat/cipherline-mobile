//! DEV TOOL (not shipped): write this core's 224x224 RGB model input for each file of a dump manifest (`<i>.core.rgb`), to
//! compare pixel-wise with Chrome's. Numbers only; no picture is displayed.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let man: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(format!("{}/manifest.json", a[1])).unwrap()).unwrap();
    for e in &man {
        let bytes = std::fs::read(e["file"].as_str().unwrap()).unwrap();
        let fr = cl_sync::explicit::prep::sample_frames(&bytes).unwrap();
        std::fs::write(format!("{}/{}.core.rgb", a[1], e["i"]), cl_sync::explicit::prep::to_input(&fr[0], cl_sync::explicit::Filter::DEFAULT)).unwrap();
    }
}
