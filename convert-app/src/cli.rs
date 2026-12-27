//! El conversor de ACECM dentro de este mismo .exe. Corre como proceso aparte para poder pararlo y
//! para que un fallo suyo no se lleve la ventana.

/// Con esta variable el .exe hace de conversor en vez de abrir la ventana.
pub const CHILD: &str = "AC_A_EVO_CONVERSOR";

/// Lo único que la app necesita del conversor.
const ALLOWED: [&str; 5] = ["car", "check-car", "car-id", "car-lock", "reset-car-settings"];

#[allow(warnings, clippy::all)]
mod aceconv_cli {
    include!(concat!(env!("OUT_DIR"), "/aceconv_cli.rs"));

    pub fn entry() {
        main();
    }
}

/// Devuelve `false` si toca abrir la ventana.
pub fn run_if_child() -> bool {
    if std::env::var_os(CHILD).is_none() {
        return false;
    }
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("interior") if args.len() > 2 => match crate::interior::report(args[2].as_ref()) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("error: {e:#}");
                std::process::exit(1);
            }
        },
        Some(command) if ALLOWED.contains(&command) => aceconv_cli::entry(),
        _ => {
            eprintln!("error: orden no admitida");
            std::process::exit(1);
        }
    }
    true
}
