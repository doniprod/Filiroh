#![windows_subsystem = "windows"]

mod desktop;

fn main() {
    let error = match std::panic::catch_unwind(desktop::run) {
        Ok(Ok(())) => return,
        Ok(Err(err)) => format!("{err:#}"),
        Err(_) => "Filiroh a rencontré une erreur inattendue. Relancez l’application.".into(),
    };
    eprintln!("{error}");
    rfd::MessageDialog::new()
        .set_title("Filiroh")
        .set_level(rfd::MessageLevel::Error)
        .set_description(error)
        .show();
    std::process::exit(1);
}
