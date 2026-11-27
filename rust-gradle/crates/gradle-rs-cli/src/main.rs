fn main() {
    match gradle_rs_cli::run(std::env::args().skip(1)) {
        Ok(output) => {
            if !output.is_empty() {
                println!("{output}");
            }
        }
        Err(error) => {
            eprintln!("gradle-rs: {error}");
            std::process::exit(1);
        }
    }
}
