//! Offline verifier for a private loopback research profile. No GPU or game dependencies.
//! Run in the client profile after the first successful join.
#![forbid(unsafe_code)]
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use tern_panel::Fitter;

fn bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| e.to_string();
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if !meta.is_file() || meta.len() > max {
        return Err("expected a bounded, regular file".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(error)?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > max {
        return Err("file grew while reading".into());
    }
    Ok(bytes)
}

fn prepare(
    root: &Path,
    asset: &Path,
    profile: &Path,
    tag: &str,
) -> Result<(PathBuf, String), String> {
    if tag.is_empty()
        || tag.len() > 60
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("use a short alphanumeric session label".into());
    }
    let bytes = bounded(asset, 1024 * 1024)?;
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let key = blake3::hash(&bytes).to_hex().to_string();
    let cache = root.join("larp/mods-data/sixm/stream-cache").join(&sha);
    if bytes != bounded(&cache, 1024 * 1024)? {
        return Err("verified client cache differs from input".into());
    }
    let local = String::from_utf8(bounded(profile, 7500)?).map_err(|_| "profile must be UTF-8")?;
    let input = format!("{sha}\n{key}\n{}\n", local.trim());
    if Fitter::from_cache(root, &input).is_none() {
        return Err("invalid panel, cache, geometry or fit profile".into());
    }
    Ok((root.join(format!("tern-{tag}.ready")), input))
}

fn run() -> Result<(), String> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let [asset, profile, session] = args.as_slice() else {
        return Err("usage: tern-panel <original.s6car> <private-profile.txt> <session>".into());
    };
    let root = PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .ok_or("set LOCALAPPDATA to the isolated client profile")?,
    );
    let (path, input) = prepare(
        &root,
        Path::new(asset),
        Path::new(profile),
        session.to_str().ok_or("invalid session label")?,
    )?;
    let mut out =
        fs::File::create_new(&path).map_err(|e| format!("choose a fresh session label ({e})"))?;
    out.write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    out.sync_all().map_err(|e| e.to_string())?;
    println!("Local profile ready for this session. Keep it out of the project.");
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_are_never_paths() {
        for s in [
            "", "../../a", "x.ready", r"a\b", "f:abc", "x/y", "/x", "a b",
        ] {
            assert!(
                prepare(Path::new("."), Path::new("absent"), Path::new("absent"), s)
                    .unwrap_err()
                    .contains("label")
            )
        }
    }
}
