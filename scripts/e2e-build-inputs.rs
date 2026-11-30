#[path = "../tests/spawn_diag/build_inputs.rs"]
mod build_inputs;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let [bin, dep_info, pending] = args.as_slice() else {
        return Err("usage: e2e-build-inputs <binary> <cargo-dep-info> <pending-inputs>".into());
    };
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    build_inputs::publish(bin, dep_info, pending, &root)
        .map_err(|error| format!("헤드리스 빌드 입력을 확인하지 못했다: {error}"))
}
