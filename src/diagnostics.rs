use std::{
    fmt,
    fs::{File, OpenOptions},
    io::Write,
    sync::{Mutex, OnceLock},
};

pub fn write(arguments: fmt::Arguments<'_>) {
    static OUTPUT: OnceLock<Option<Mutex<File>>> = OnceLock::new();
    let output = OUTPUT.get_or_init(|| {
        std::env::var_os("RUSTGIT_DIAGNOSTICS_LOG").and_then(|path| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .ok()
                .map(Mutex::new)
        })
    });
    if let Some(output) = output {
        if let Ok(mut output) = output.lock() {
            let _ = writeln!(output, "{arguments}");
        }
    } else {
        // A detached desktop application can outlive its parent's stderr pipe.
        // Diagnostic output must never panic inside a Windows callback.
        let _ = writeln!(std::io::stderr().lock(), "{arguments}");
    }
}

#[macro_export]
macro_rules! diagnostic {
    ($($argument:tt)*) => {
        $crate::diagnostics::write(format_args!($($argument)*))
    };
}
