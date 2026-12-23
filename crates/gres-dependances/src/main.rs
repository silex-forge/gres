//! Binaire `gres-dependances` : voir `gres_dependances::cli`.

#![forbid(unsafe_code)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(gres_dependances::cli::run(&args));
}
