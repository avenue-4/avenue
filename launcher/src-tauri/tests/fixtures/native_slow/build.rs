//! A build script that takes two minutes, through a child process where there is a `sleep`: the builder must be
//! able to cancel it and end that child too.

fn main() {
    #[cfg(unix)]
    {
        // The argument is a marker the test looks for in the process list.
        let _ = std::process::Command::new("sleep").arg("7391").status();
    }
    #[cfg(not(unix))]
    std::thread::sleep(std::time::Duration::from_secs(120));
}
