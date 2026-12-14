mod app;

fn main() {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("{}", app::version_label());
        return;
    }
    if std::env::args().any(|arg| arg == "--check-resources") {
        match app::state::bundled_word_lists() {
            Ok(data) => println!(
                "{} dictionary entries, {} Russian forms, {} spelling rules",
                data.words.len(),
                macswitcher_core::vocabulary::russian_form_count(),
                data.typos.len()
            ),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--current") {
        app::current_source();
        return;
    }
    if let Some(id) = std::env::args()
        .position(|arg| arg == "--select")
        .and_then(|at| std::env::args().nth(at + 1))
    {
        if !app::select_source(&id) {
            eprintln!("layout not selected: {id}");
            std::process::exit(1);
        }
        println!("selected {id}");
        return;
    }
    if std::env::args().any(|arg| arg == "--caps") {
        app::caps();
        return;
    }
    if std::env::args().any(|arg| arg == "--tree") {
        app::probe_tree();
        return;
    }
    if std::env::args().any(|arg| arg == "--ax") {
        app::probe_ax();
        return;
    }
    if std::env::args().any(|arg| arg == "--probe") {
        app::probe();
        return;
    }
    std::process::exit(app::run());
}
