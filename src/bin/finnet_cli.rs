use std::io::{self, Read};

fn main() {
    let mut buf = String::new();
    if io::stdin().read_to_string(&mut buf).is_ok() && !buf.trim().is_empty() {
        println!("{{\"status\":\"ready\",\"input_bytes\":{}}}", buf.len());
    } else {
        println!("finnet-cli v0.1.0 — pass a StressSpec JSON payload via stdin.");
    }
}
