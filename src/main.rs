use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "gui")]
    if args.iter().any(|a| a == "open") {
        let window = std::env::current_exe().map(|exe| exe.with_file_name(format!("ripplemap-window{}", std::env::consts::EXE_SUFFIX)));
        let started = window.and_then(|w| std::process::Command::new(w).args(args.iter().filter(|a| *a != "open")).spawn());
        if let Err(error) = started {
            eprintln!("The window could not be opened: {error}");
            std::process::exit(1);
        }
        return;
    }
    match ripplemap::run(&args) {
        // A closed pipe (| head) is not an error
        Ok(text) if text.is_empty() => {}
        Ok(text) => _ = writeln!(std::io::stdout(), "{text}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
