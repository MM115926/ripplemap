use std::io::{IsTerminal, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // This program ends after each answer: a check goes on in another one
    if args.last().is_none_or(|a| a != "mcp") {
        let _ = ripplemap::check::LAUNCH.set(Vec::new());
    }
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
        Ok(text) => {
            _ = writeln!(std::io::stdout(), "{text}");
            ask(&args);
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

/// The first time in a project, whether its compiler should check the links too. Only to a person.
fn ask(args: &[String]) {
    if ![std::io::stdin().is_terminal(), std::io::stdout().is_terminal()].iter().all(|t| *t) {
        return;
    }
    let Some((roots, names)) = ripplemap::offer(args) else { return };
    print!("\nThese links are read from the text. A compiler ({names}) can prove them, again each time the code changes.\n\
            It runs this project's build files, so say yes only if you trust it. Turn it on? [y/n, Enter to decide later] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    let on = match answer.trim().to_lowercase().as_str() {
        "y" | "yes" => true,
        "n" | "no" => false,
        _ => return,
    };
    let mut live = ripplemap::Live::of(&roots, Vec::new(), false);
    match live.check(on).and_then(|_| live.refresh()) {
        Ok(_) if on => println!("On. The first check has started; ripplemap check says how it goes."),
        Ok(_) => println!("Off. ripplemap check on turns it on."),
        Err(error) => eprintln!("{error}"),
    }
}
