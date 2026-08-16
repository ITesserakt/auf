use std::{
    borrow::Cow,
    env,
    ffi::{OsStr, OsString},
    fs::File,
    io::{Read, Seek, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    str::FromStr,
    sync::LazyLock,
    time::Duration,
};

use paramparser::{ArgMatch, ParamParser};

use compat::*;

#[cfg(feature = "anyhow")]
mod compat {
    pub use anyhow::{anyhow, bail};

    pub type Error = anyhow::Error;
    pub type Result<T> = anyhow::Result<T>;
}

#[cfg(not(feature = "anyhow"))]
mod compat {
    pub type Error = Box<dyn std::error::Error>;
    pub type Result<T> = std::result::Result<T, Error>;

    #[macro_export]
    macro_rules! anyhow {
        ($text:literal) => {{
            struct Wrapper(&'static str);
            impl std::fmt::Display for Wrapper {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "{}", self.0)
                }
            }
            impl std::error::Error for Wrapper {}
            impl std::fmt::Debug for Wrapper {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "{}", self.0)
                }
            }

            Box::new(Wrapper($text))
        }};
        ($text:literal, $($arg:expr$(,)?)+) => {{
            struct Wrapper(String);
            impl std::fmt::Display for Wrapper {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "{}", self.0)
                }
            }
            impl std::error::Error for Wrapper {}
            impl std::fmt::Debug for Wrapper {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "{}", self.0)
                }
            }
            Box::new(Wrapper(format!($text, $($arg)+)))
        }};
    }

    #[macro_export]
    macro_rules! bail {
        ($text:literal) => {
            return Err($crate::anyhow!($text))
        };
        ($text:literal, $($arg:expr$(,)?)+) => {
            return Err($crate::anyhow!($text, $($arg)+))
        };
    }
}

static HTTP_HEADER: &'static str = r#"HTTP/1.1 200 OK
Server: Auf
Accept-Ranges: bytes
Content-Type: application/octet-stream
Keep-Alive: timeout=30
Content-Length:"#;

static DEFAULT_CONFIG_PATH: LazyLock<String> = LazyLock::new(|| {
    let home_var = env::var_os("HOME");
    let home_location = home_var.as_deref().unwrap_or(OsStr::new("/root"));
    format!("{}/.config/auf.conf", home_location.display())
});
static DEFAULT_CONFIG_CONTENT: &'static str = r#"archiveSuffix = tar.gz
tar -czf $(archiveName).$(archiveSuffix) $(archiveSources)
"#;

static HELP_MESSAGE_CONTENT: &'static str = r#"usage: auf [option...] <file>
auf - utility for sharing files via http.
If directory passed as file it will be shared in compressed form.

-i,--ip <ip>
    specify an ip address of this http server (default is 127.0.0.1).
-p,--port <port>
    specify a port (default is 8080).
--write-conf [path]
    writes default config to specified path or ~/.config/auf.conf
-c,--config <config path>
    specify a config with compression rules"#;

#[derive(Debug)]
struct CliArgs {
    ip: IpAddr,
    port: u16,
    config_path: PathBuf,
    sources: PathBuf,
}

#[derive(Debug)]
struct Config {
    archive_suffix: Cow<'static, str>,
    archiver_rule: String,
}

impl CliArgs {
    fn get_archive_name(&self) -> Result<OsString> {
        match self.sources.file_name() {
            Some(basename) => Ok(basename.to_os_string()),
            None => Ok(OsString::from("auf")),
        }
    }

    fn parse_from_args(parser: &mut ParamParser) -> Result<Self> {
        let ip = parser
            .parse_param(ArgMatch::either("i", "ip"))
            .unwrap_or(Ok(Ipv4Addr::new(127, 0, 0, 1).into()))?;
        let port = parser
            .parse_param(ArgMatch::either("p", "port"))
            .unwrap_or(Ok(8080))?;
        let config_path = match parser.parse_param::<PathBuf>(ArgMatch::either("c", "config")) {
            Some(Ok(path)) if path.exists() => path.canonicalize()?,
            Some(Ok(_)) => bail!("Config file does not exists"),
            None if Path::new(&*DEFAULT_CONFIG_PATH).exists() => {
                PathBuf::from(&*DEFAULT_CONFIG_PATH)
            }
            None => {
                std::fs::write(&*DEFAULT_CONFIG_PATH, DEFAULT_CONFIG_CONTENT)?;
                PathBuf::from(&*DEFAULT_CONFIG_PATH)
            }
        };
        let mut queue = parser.as_queue();
        let sources = match queue.pop_parse() {
            Some(Ok(value)) => value,
            None => bail!("You have to specify directory/file for sharing"),
        };

        Ok(CliArgs {
            ip,
            port,
            config_path,
            sources,
        })
    }
}

impl Config {
    fn line_iterator(contents: &str) -> impl Iterator<Item = Cow<'_, str>> {
        let mut rest = contents;
        std::iter::from_fn(move || {
            let mut line = String::new();
            let mut current_tail = rest;
            loop {
                if rest.is_empty() {
                    return None;
                }

                return if let Some((head, tail)) = current_tail.split_once('\n') {
                    if let Some(prefix) = head.strip_suffix('\\') {
                        line.push_str(prefix);
                        current_tail = tail;
                        continue;
                    }
                    rest = tail;
                    // if line is not continuous, and we didn't save buffer
                    if line.is_empty() {
                        Some(head.into())
                    } else {
                        line.push_str(head);
                        Some(line.into())
                    }
                } else if line.is_empty() {
                    rest = "";
                    Some(current_tail.into())
                } else {
                    rest = "";
                    line.push_str(current_tail);
                    Some(line.into())
                };
            }
        })
    }

    fn archive_directory(&self, path: &str, sources: &Path) -> Result<()> {
        let archiver_argv = self
            .archiver_rule
            .replace("$(archiveName)", path)
            .replace("$(archiveSources)", sources.to_string_lossy().as_ref())
            .replace("$(archiveSuffix)", &self.archive_suffix);
        let Some((archiver_program, archiver_args)) = archiver_argv.split_once(' ') else {
            bail!(
                "No arguments passed to archive. Add `$(archiveSources)` to the archiver rule in config or regenerate default one with `--write-conf`"
            );
        };
        let mut inside_quotes = false;
        let archiver_args = archiver_args.split(|it| {
            if it == '"' {
                inside_quotes = !inside_quotes;
            }
            it == ' ' && !inside_quotes
        });

        let status = Command::new(archiver_program)
            .args(archiver_args)
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()?;
        if !status.success() {
            bail!("Archiver program is failed to process sources: {}", status)
        }

        Ok(())
    }
}

impl FromStr for Config {
    type Err = Error;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let mut archiver_rule = None;
        let mut archive_suffix = None;

        for line in Self::line_iterator(s) {
            let property = line.split_once('=').map(|it| (it.0.trim(), it.1.trim()));
            match property {
                Some(("archiveSuffix", value)) => archive_suffix = Some(value.to_string()),
                Some((name, _)) => eprintln!("Unknown property in config: {name}"),
                None => archiver_rule = Some(line.to_string()),
            }
        }

        Ok(Self {
            archive_suffix: archive_suffix.map_or("tar.gz".into(), |it| it.into()),
            archiver_rule: archiver_rule.ok_or(anyhow!(
                "No rule to archive sources is specified. Consider adding one or regenerating default config using `--write-conf`"
            ))?,
        })
    }
}

fn write_default_config(parser: &mut ParamParser) -> Result<PathBuf> {
    let config_path = Path::new(
        parser
            .get_param(ArgMatch::long("write-conf"))
            .unwrap_or(&DEFAULT_CONFIG_PATH),
    );
    let mut file = File::create(config_path)?;
    file.write_all(DEFAULT_CONFIG_CONTENT.as_bytes())?;
    Ok(config_path.to_path_buf())
}

fn prepare_sources(args: &CliArgs) -> Result<PathBuf> {
    let archive_name = args.get_archive_name()?;
    if args.sources.is_file() {
        return Ok(args.sources.clone());
    }

    let mut archive_path = format!("/tmp/{}", archive_name.display());
    let config_contents = std::fs::read_to_string(&args.config_path)?;
    let config: Config = config_contents.parse()?;

    eprintln!("Compressing directory into archive...");
    config.archive_directory(&archive_path, &args.sources)?;
    archive_path.push('.');
    archive_path.push_str(&config.archive_suffix);
    Ok(PathBuf::from(archive_path))
}

fn handle_clients(
    archive: &mut File,
    archive_name: Option<&OsStr>,
    socket: TcpListener,
    continuous: bool,
) -> Result<()> {
    if !continuous {
        let (mut stream, addr) = socket.accept()?;
        eprintln!("Connected new client at {}", addr);
        transfer_archive(archive, archive_name, &mut stream)?;
    } else {
        for result in socket.incoming() {
            let mut stream = result?;
            let address = stream.peer_addr()?;
            eprintln!("Connected new client at {address}");
            if let Err(e) = transfer_archive(archive, archive_name, &mut stream) {
                eprintln!("\tFrom client {address}: {e}");
            }
        }
    }
    Ok(())
}

fn transfer_archive(
    archive: &mut File,
    archive_name: Option<&OsStr>,
    socket: &mut TcpStream,
) -> std::io::Result<()> {
    archive.rewind()?;
    socket.set_write_timeout(Some(Duration::from_secs(30)))?;
    socket.read(&mut [0; 8 * 1024])?;

    let archive_size = archive.metadata()?.len();

    writeln!(socket, "{HTTP_HEADER} {archive_size}")?;
    if let Some(name) = archive_name {
        writeln!(
            socket,
            "Content-Disposition: attachment; filename=\"{}\"",
            name.display()
        )?;
    }
    writeln!(socket)?;
    std::io::copy(archive, socket)?;
    Ok(())
}

fn main() -> Result<()> {
    let mut parser = ParamParser::new();

    if parser.is_passed(ArgMatch::either("h", "help")) {
        println!("{}", HELP_MESSAGE_CONTENT);
        return Ok(());
    }

    if parser.is_passed(ArgMatch::long("write-conf")) {
        let config_path = write_default_config(&mut parser)?;
        println!("default config is written in {}", config_path.display());
        return Ok(());
    }

    let cli_args = CliArgs::parse_from_args(&mut parser)?;
    let archive_path = prepare_sources(&cli_args)?;

    let socket = TcpListener::bind((cli_args.ip, cli_args.port))?;
    eprintln!(
        "Your shared file is hosted on http://{}:{}",
        cli_args.ip, cli_args.port,
    );
    let archive_name = archive_path.file_name().map(|it| it.to_os_string());
    let mut archive = File::open(archive_path)?;

    handle_clients(&mut archive, archive_name.as_deref(), socket, true)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{Config, DEFAULT_CONFIG_CONTENT};

    #[test]
    fn test_line_iterator() {
        let mut iter = Config::line_iterator(DEFAULT_CONFIG_CONTENT);
        assert_eq!(iter.next().as_deref(), Some("archiveSuffix = tar.gz"));
        assert_eq!(
            iter.next().as_deref(),
            Some("tar -czf $(archiveName).$(archiveSuffix) $(archiveSources)")
        );
        assert_eq!(iter.next(), None);
    }

    #[test]
    fn test_line_iterator_with_escaping() {
        let contents = r#"hello \
world!
1234"#;
        let mut iter = Config::line_iterator(contents);
        assert_eq!(iter.next().as_deref(), Some("hello world!"));
        assert_eq!(iter.next().as_deref(), Some("1234"));
        assert_eq!(iter.next(), None);
    }

    #[test]
    fn test_line_iterator_empty_lines() {
        let contents = "\n\n\n";

        let mut iter = Config::line_iterator(contents);
        assert_eq!(iter.next().as_deref(), Some(""));
        assert_eq!(iter.next().as_deref(), Some(""));
        assert_eq!(iter.next().as_deref(), Some(""));
        assert_eq!(iter.next(), None);
    }

    #[test]
    fn test_line_iterator_with_end_escaping() {
        let contents = "1234\n1234\\\n1234";

        let mut iter = Config::line_iterator(contents);
        assert_eq!(iter.next().as_deref(), Some("1234"));
        assert_eq!(iter.next().as_deref(), Some("12341234"));
        assert_eq!(iter.next(), None);
    }
}
