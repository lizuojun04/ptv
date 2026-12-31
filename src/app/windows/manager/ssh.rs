use super::*;
use glob::glob;

pub(super) fn aliases() -> io::Result<Vec<String>> {
    read(&std::env::home_dir().ok_or_else(|| io::Error::other("No home directory"))?)
}

fn read(home: &Path) -> io::Result<Vec<String>> {
    let mut aliases = Vec::new();
    scan(
        home,
        &home.join(".ssh/config"),
        &mut HashSet::new(),
        &mut aliases,
    )?;
    let mut seen = HashSet::new();
    aliases.retain(|a| seen.insert(a.to_ascii_lowercase()));
    Ok(aliases)
}

fn scan(
    home: &Path,
    path: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<String>,
) -> io::Result<()> {
    let path = match path.canonicalize() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    if !path.is_file() || !visited.insert(path.clone()) {
        return Ok(());
    }
    for line in fs::read_to_string(&path)?.lines() {
        let Some((key, rest)) = line.trim_start().split_once([' ', '\t', '=']) else {
            continue;
        };
        let include = key.eq_ignore_ascii_case("Include");
        if !include && !key.eq_ignore_ascii_case("Host") {
            continue;
        }
        let args = rest.trim_start().trim_start_matches('=').trim_start();
        let names = shell_words::split(args)
            .map_err(|_| io::Error::other(format!("Invalid {key} in {}", path.display())))?;
        for name in names {
            if include {
                let pattern = match name.strip_prefix("~/") {
                    Some(file) => home.join(file),
                    None => home.join(".ssh").join(name),
                };
                for file in glob(&pattern.to_string_lossy()).map_err(io::Error::other)? {
                    scan(home, &file.map_err(io::Error::other)?, visited, out)?;
                }
            } else if ws::target(&format!("{name}:")).is_some_and(|(alias, _)| alias == name) {
                out.push(name);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_concrete_aliases_in_order_without_evaluating_ssh_commands() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let ssh = home.join(".ssh");
        assert!(read(home).unwrap().is_empty());
        fs::create_dir_all(ssh.join("config.d")).unwrap();
        fs::write(ssh.join("config"), "  hOSt = first 'second' !no * *.local a? -x a:b # ignored\n HostName private\nInclude config.d/*.conf ~/extra\nHost FIRST last\n").unwrap();
        fs::write(
            ssh.join("config.d/one.conf"),
            "Include config\nHost=third\n",
        )
        .unwrap();
        fs::write(home.join("extra"), "Host fourth\nMatch exec nothing\n").unwrap();
        assert_eq!(
            read(home).unwrap(),
            ["first", "second", "third", "fourth", "last"]
        );
    }
}
