use powerio_gas::{read_json, read_matgas, write_json};
use serde_json::json;

fn main() {
    for path in std::env::args_os().skip(1) {
        let path = std::path::PathBuf::from(path);
        let input = std::fs::read(&path).unwrap();
        let output = match read_matgas(input.clone()) {
            Ok(module) => {
                let gas = module.value();
                assert_eq!(read_json(write_json(gas).unwrap()).unwrap().value(), gas);
                let buffer = module.source().unwrap().primary_buffer().unwrap();
                assert_eq!(buffer.content_bytes(), input);
                let notes: Vec<_> = module
                    .diagnostics()
                    .iter()
                    .map(|d| json!([d.code(), d.message()]))
                    .collect();
                json!({"case":gas,"diagnostics":notes})
            }
            Err(error) => json!({"error":error.to_string(),"code":error.diagnostics()[0].code()}),
        };
        println!(
            "{}",
            json!({"name":path.file_stem().unwrap().to_str().unwrap(),"output":output})
        );
    }
}
