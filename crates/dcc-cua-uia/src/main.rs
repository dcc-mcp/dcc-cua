#[cfg(windows)]
fn main() {
    let args =
        match dcc_cua_uia::auth::parse_worker_args(std::env::args().skip(1), std::process::id()) {
            Ok(parsed) => parsed,
            Err(error) => {
                eprintln!("dcc-cua-uia: {error}");
                std::process::exit(2);
            }
        };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(error) => {
            eprintln!("dcc-cua-uia: failed to start Tokio runtime: {error}");
            std::process::exit(1);
        }
    };

    if let Err(error) = runtime.block_on(dcc_cua_uia::windows_server::run_server(args)) {
        eprintln!("dcc-cua-uia: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dcc-cua-uia is a Windows-only UIAccess worker.");
    std::process::exit(2);
}
