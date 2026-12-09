//! LucinaNet on Servo, painted by the machine's GPU where one can be opened and in software by swgl
//! otherwise. See `lucinanet_ui::main` for the command line.

mod clipboard;
mod css_prefs;
mod doors;
mod domains;
mod engine;
mod errlog_glue;
mod gpu;
mod home;
#[cfg(feature = "media")]
mod media_images;
mod marks;
#[cfg(any(feature = "mp", test))]
mod mp;
mod pagetext;
mod persist;
#[cfg(feature = "harness")]
mod probes;
mod rules;
mod settings_page;
mod soft;
mod updater;
mod vsync;
mod vault;
mod visits;
mod zoom;

/// jemalloc for all the program, C++ included: musl's malloc is slow across threads and keeps what it gets.
/// One arena per core would hold memory for little gain. Freed pages go back to the OS after a second, not after
/// three: a playing video allocates and frees a picture's worth every frame, and the three seconds of decay held
/// that as resident memory (`REPORT-CPU.md`, RAM #2).
///
/// The name it must be exported under is the name the built library looks for, and on macOS that is not this one:
/// `tikv-jemalloc-sys` forces `--with-jemalloc-prefix=_rjem_` on Apple targets (its `build.rs` takes the prefix for
/// every target in `NO_UNPREFIXED_MALLOC_TARGETS`, which Apple is in even with `unprefixed_malloc_on_supported_platforms`
/// asked for), and jemalloc then reads the global as `_rjem_malloc_conf`. Exported plainly the string was compiled and
/// never read, so a Mac run decayed on the three second default whatever this said (LN-C175).
#[cfg_attr(not(target_os = "macos"), unsafe(no_mangle))]
#[cfg_attr(target_os = "macos", unsafe(export_name = "_rjem_malloc_conf"))]
pub static malloc_conf: JemallocConf = JemallocConf(c"narenas:4,dirty_decay_ms:1000,muzzy_decay_ms:1000".as_ptr());

#[repr(transparent)]
pub struct JemallocConf(*const std::ffi::c_char);

// SAFETY: it points at a string constant.
unsafe impl Sync for JemallocConf {}

/// `lucinanet --daily-digest [days]`: the morning report, printed, and the process ends there.
///
/// It is the whole of the point of the daily telemetry — one command answers what this build was like
/// to use, which is a question a person dogfooding it has and cannot otherwise ask without a developer
/// tool. Nothing is started to answer it: no engine, no window, no crypto provider, no network. The
/// report reads `<profile>/errors.jsonl` and the newest `days` of the `<profile>/daily-*.jsonl` beside
/// it, so a number after the flag is how far back to look and no number is everything the log keeps.
///
/// Returns whether the flag was on the line, which is how `main` knows to stop before the browser.
fn daily_digest() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let Some(at) = args.iter().position(|arg| arg == "--daily-digest") else {
        return false;
    };
    // Anything that is not a number after the flag is the address the person meant to load: the window
    // falls back to the fortnight the writer keeps rather than reading a URL as a count of days.
    let days = args
        .get(at + 1)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(lucinanet_errlog::DAILY_KEEP_DAYS as usize);
    match engine::profile_dir() {
        Some(dir) => print!("{}", lucinanet_errlog::daily_digest(&dir.join(errlog_glue::LOG_FILE), &dir, days)),
        // `LUCINANET_PROFILE_DIR=none`: the lines died with the runs that wrote them.
        None => println!("lucinanet: no profile directory, so nothing was recorded to read back."),
    }
    true
}

fn main() {
    lucinanet_ui::phase("main");
    // The decay, told to the running allocator as well as through the global above: a `malloc_conf` that reaches no
    // jemalloc - the prefixed Mac build before LN-C175 - left jemalloc's own default standing with nothing to say
    // about it, and the residency that cost is what `LinkedIn`/`Reddit`/`YouTube` measured. Before the content-process
    // branch, so a child that runs script gets it too.
    engine::set_jemalloc_decay();
    // CO-C083: a content process is this same binary started by the browser as `--content-process <token>`. It runs script for
    // the browser and nothing else, so it takes the line before the daily report, the crypto provider or a window.
    #[cfg(feature = "mp")]
    {
        let args: Vec<String> = std::env::args().collect();
        if let Some(token) = mp::content_process_token(&args) {
            content_process(token.to_string());
            return;
        }
    }
    // The report first, before anything a browser needs is stood up: it is a reader of two files and
    // nothing else, and a person asking it a question does not want a window opened to answer.
    if daily_digest() {
        return;
    }
    // LN-C142: `--help` answers here, before the profile directory is read, before the crypto provider is installed and
    // before a probe can take the line - a measurement build asked for its usage starts nothing at all. A normal build has
    // no `--help` of its own (it refuses it as an unknown option), so this arm compiles only into a harness build.
    #[cfg(feature = "harness")]
    {
        let args: Vec<String> = std::env::args().collect();
        if matches!(lucinanet_ui::parse_mode(&args), lucinanet_ui::Mode::Usage) {
            println!("{}", lucinanet_ui::USAGE);
            lucinanet_ui::exit_now();
        }
    }
    engine::set_js_fn_cache_dir();
    rustls_graviola::default_provider()
        .install_default()
        .expect("a crypto provider");
    // The diagnostic subcommands are in a `harness` build only: the shipped binary has none of them (probes.rs).
    #[cfg(feature = "harness")]
    {
        let args: Vec<String> = std::env::args().collect();
        if probes::dispatch(&args) {
            return;
        }
    }
    lucinanet_ui::main(engine::start)
}


/// The `--content-process` child. Its media backend is its own: Servo keeps it in a process-global `OnceLock`
/// (`servo:components/servo/servo.rs:182-197`) that the browser's `set_media_backend` call cannot reach, and without it
/// `<video>` in this process would fall back to servo-media's dummy backend.
#[cfg(feature = "mp")]
fn content_process(token: String) {
    engine::set_js_fn_cache_dir();
    #[cfg(feature = "media")]
    servo::set_media_backend(lucinanet_media::backend);
    servo::run_content_process(token);
}
