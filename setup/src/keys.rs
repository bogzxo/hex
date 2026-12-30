//! The keys that releases are signed with, for `hexrs-pack`. The private halves never leave the two folders that are named on the command
//! line, each is encrypted with a password, and neither a password nor such a folder is ever printed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use minisign::{KeyAlgorithm, KeyPair, SecretKey, SecretKeyBox};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::core::PCWSTR;

use crate::list::{CHANGES, KEYS, List, Trust, change};
use crate::release::{comment, is_public, list_in, newest, refused};

/// The one that signs, and the one for the day on which that is lost.
pub const NAMES: [&str; 2] = ["main", "spare"];
/// What the file of a key says about it. A list for the public isn't signed with one that was made for a test.
const REAL: &str = "Hex release key";
const TEST: &str = "Hex test key";
/// How every private key begins that `minisign` writes, with a password and without one. It is put together so that this file isn't one.
const BEGINS: [[&str; 2]; 4] = [["RWRT", "Y0Iy"], ["RWQA", "AEIy"], ["U0xT", "Y0Iy"], ["U0wA", "AEIy"]];
/// The part of a private key that its password protects, at the end of its bytes, and the salt before it.
const PROTECTED: usize = 104;
const SALT: std::ops::Range<usize> = 6..38;
/// How much work and memory a password costs, as `minisign` writes it behind the salt, and the same for scrypt.
const COST: [u64; 2] = [1 << 20, 1 << 25];
const SCRYPT: (u8, u32, u32) = (15, 8, 1);

/// Makes both pairs and gives back their public halves. The passwords are long and random, and only this account of Windows can read them.
pub fn make(to: &Path, copy: &Path, is_test: bool) -> io::Result<[String; 2]> {
    let places = [to, copy];
    if places.iter().any(|place| fs::read_dir(place).is_ok_and(|mut inside| inside.next().is_some())) {
        return refused("one of the two folders isn't empty, and keys are never replaced");
    }
    for place in places {
        fs::create_dir_all(place)?;
        only_for_me(place)?;
    }
    let mut public = Vec::new();
    for name in NAMES {
        let mut random = [0; 32];
        fill(&mut random)?;
        let password: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let pair = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(password.clone())).map_err(io::Error::other)?;
        let secret = pair.sk.to_box(Some(if is_test { TEST } else { REAL })).map_err(io::Error::other)?.into_string();
        let protected = protect(password.as_bytes())?;
        for place in places {
            fs::write(file(place, name, "key"), &secret)?;
            fs::write(file(place, name, "password"), &protected)?;
            fs::write(file(place, name, "pub"), pair.pk.to_box().map_err(io::Error::other)?.into_string())?;
        }
        public.push(pair.pk.to_base64());
    }
    // A key that can't be read again would be noticed at the next release, too late.
    let public = [public[0].clone(), public[1].clone()];
    if places.iter().map(|place| check(place)).collect::<io::Result<Vec<_>>>()?.iter().any(|read| *read != public) {
        return refused("the two folders don't have the same keys");
    }
    Ok(public)
}

/// Reads both private keys in this folder and signs a text with each. The public one beside it has to accept that, as an installed
/// program would. Gives back the public ones.
pub fn check(place: &Path) -> io::Result<[String; 2]> {
    let mut found = Vec::new();
    for name in NAMES {
        let public = public(place, name)?;
        let signed = minisign::sign(None, &open(place, name)?, &b"check"[..], None, None).map_err(io::Error::other)?.into_string();
        let accepts = || minisign_verify::PublicKey::from_base64(&public)?.verify(b"check", &minisign_verify::Signature::decode(&signed)?, false);
        accepts().map_err(|_| io::Error::other(format!("{name}.key and {name}.pub don't belong together")))?;
        found.push(public);
    }
    Ok([found[0].clone(), found[1].clone()])
}

/// Gives both keys a password that somebody remembers, in every folder that has them. Only then the random ones are deleted.
pub fn own_password(places: &[PathBuf], password: &str) -> io::Result<()> {
    if password.chars().count() < 12 {
        return refused("the password needs at least twelve characters");
    }
    let mut keys = Vec::new();
    for name in NAMES {
        let key = open(&places[0], name)?;
        let text = with_password(&key, &about(&places[0], name)?, password)?;
        // Read again before anything is replaced.
        if SecretKeyBox::from_string(&text).and_then(|text| text.into_secret_key(Some(password.into()))).map_err(io::Error::other)? != key {
            return refused(format!("{name}.key can't be read with the new password, nothing was changed"));
        }
        keys.push((name, public(&places[0], name)?, text));
    }
    for place in places {
        for (name, own, text) in &keys {
            if public(place, name)? != *own {
                return refused(format!("the folders have different keys with the name {name}"));
            }
            let path = file(place, name, "key");
            crate::disk::replace_with(&path, text.as_bytes()).map_err(|fault| io::Error::other(fault.to_string()))?;
        }
    }
    for place in places {
        for name in NAMES {
            match fs::remove_file(file(place, name, "password")) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}

/// The file of a private key as `minisign` writes it. Its library can't change a password, so this is done here after its description:
/// the key is mixed with what scrypt makes of the password and of a new salt.
fn with_password(key: &SecretKey, about: &str, password: &str) -> io::Result<String> {
    let mut bytes = key.to_bytes();
    let number = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"));
    if [number(38), number(46)] != COST {
        return refused("the key was made by another program, whose passwords cost another amount of work");
    }
    let params = scrypt::Params::new(SCRYPT.0, SCRYPT.1, SCRYPT.2).map_err(io::Error::other)?;
    fill(&mut bytes[SALT])?;
    let mut mix = [0; PROTECTED];
    scrypt::scrypt(password.as_bytes(), &bytes[SALT], &params, &mut mix).map_err(io::Error::other)?;
    let start = bytes.len() - PROTECTED;
    bytes[start..].iter_mut().zip(mix).for_each(|(byte, mix)| *byte ^= mix);
    SecretKey::from_bytes(&bytes).and_then(|key| key.to_box(Some(about))).map(SecretKeyBox::into_string).map_err(io::Error::other)
}

/// Signs the list of a release and gives back what was signed. For the public only a key counts that is built in, and for a trial only one
/// that isn't.
pub fn sign(to: &Path, kept: &Path, keys: &Path, name: &str) -> io::Result<List> {
    let path = list_in(to)?;
    let bytes = fs::read(&path)?;
    let list: List = serde_json::from_slice(&bytes)?;
    list.is_sound().or_else(refused)?;
    let (is_public, is_test) = (is_public(&list), about(keys, name)? == TEST);
    if is_public == is_test {
        return refused(if is_test { "this release is for the public, and the key was made for a test" } else { "this release is a trial, and the key is a real one" });
    }
    nothing_secret(&kept.join(list.version.as_str()), Some(keys))?;
    nothing_secret(to, Some(keys))?;
    let key = open(keys, name)?;
    let signature = minisign::sign(None, &key, &bytes[..], Some(&comment(&list)), Some("signature of Hex")).map_err(io::Error::other)?.into_string();
    let signature = if is_public { signature + CHANGES } else { signature };
    if is_public {
        Trust::ours().and_then(|trust| trust.on(&list.platform).open(bytes, signature.clone().into_bytes())).map_err(|fault| io::Error::other(format!("the programs of this release wouldn't take this key: {fault}")))?;
    }
    fs::write(format!("{}.minisig", path.display()), signature)?;
    Ok(list)
}

/// Signs a download that no installer reads, such as the archive for Linux or HIDL alone, into a file beside it with `.minisig` behind its
/// name. Whoever loads it can check it with `minisign` and one of our public keys. Its name is signed too, so that no other file can stand for it.
pub fn sign_file(path: &Path, keys: &Path, name: &str, is_trial: bool) -> io::Result<()> {
    if is_trial != (about(keys, name)? == TEST) {
        return refused(if is_trial { "this is a trial, and the key is a real one" } else { "this file is for the public, and the key was made for a test" });
    }
    let public = public(keys, name)?;
    if !is_trial && !KEYS.contains(&public.as_str()) {
        return refused("the programs of this release have other keys");
    }
    let Some(own) = path.file_name().and_then(|own| own.to_str()) else { return refused("the file has no name") };
    let bytes = fs::read(path)?;
    let signature = minisign::sign(None, &open(keys, name)?, &bytes[..], Some(&format!("file:{own}")), Some("signature of Hex")).map_err(io::Error::other)?.into_string();
    let accepts = || minisign_verify::PublicKey::from_base64(&public)?.verify(&bytes, &minisign_verify::Signature::decode(&signature)?, false);
    accepts().map_err(|_| io::Error::other(format!("{name}.key and {name}.pub don't belong together")))?;
    fs::write(format!("{}.minisig", path.display()), signature)
}

/// What has to be added to `key_changes.txt` so that from the next release on the new keys count.
pub fn next(old: &Path, name: &str, new: &Path, kept: &Path) -> io::Result<String> {
    let trust = Trust::ours().or_else(|fault| refused(fault.to_string()))?;
    let from = newest(kept)?.ok_or_else(|| io::Error::other("no release is kept there yet"))? + 1;
    if NAMES.iter().any(|name| about(new, name).is_ok_and(|about| about == TEST)) {
        return refused("the new keys were made for a test");
    }
    let line = change(trust.next_change(), from, &check(new)?);
    let signature = minisign::sign(None, &open(old, name)?, line.as_bytes(), Some("Hex, new keys"), Some("signature of Hex")).map_err(io::Error::other)?;
    let text = format!("{line}\n{}\n", signature.into_string().trim_end());
    trust.and(&text).or_else(|_| refused("the old key isn't one that counts now"))?;
    Ok(text)
}

/// Looks for private keys and passwords in every file of a folder. With the folder of the keys it knows them and the name of that folder too.
pub fn nothing_secret(folder: &Path, keys: Option<&Path>) -> io::Result<()> {
    let mut secrets: Vec<Vec<u8>> = BEGINS.iter().map(|parts| parts.concat().into_bytes()).collect();
    if let Some(keys) = keys {
        let name = keys.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        secrets.push(name.trim_start_matches('.').as_bytes().to_vec());
        for name in NAMES {
            secrets.extend(fs::read_to_string(file(keys, name, "key"))?.lines().nth(1).map(|line| line.as_bytes().to_vec()));
            if let Ok(protected) = fs::read(file(keys, name, "password")) {
                secrets.push(unprotect(&protected)?);
                secrets.push(protected);
            }
        }
    }
    // An empty one would be in every file.
    secrets.retain(|secret| secret.len() > 5);
    let secrets = aho_corasick::AhoCorasick::new(secrets).map_err(io::Error::other)?;
    let mut open = vec![folder.to_owned()];
    while let Some(path) = open.pop() {
        if path.is_dir() {
            open.extend(fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?.into_iter().map(|entry| entry.path()));
        } else if secrets.stream_find_iter(fs::File::open(&path)?).next().transpose()?.is_some() {
            return refused(format!("{} has something of a private key in it", path.display()));
        }
    }
    Ok(())
}

fn file(place: &Path, name: &str, ending: &str) -> PathBuf {
    place.join(format!("{name}.{ending}"))
}

fn read(place: &Path, name: &str, ending: &str) -> io::Result<String> {
    fs::read_to_string(file(place, name, ending)).map_err(|error| io::Error::new(error.kind(), format!("{name}.{ending}: {error}")))
}

fn public(place: &Path, name: &str) -> io::Result<String> {
    read(place, name, "pub")?.lines().nth(1).map(str::to_owned).ok_or_else(|| io::Error::other(format!("{name}.pub isn't a public key")))
}

fn about(place: &Path, name: &str) -> io::Result<String> {
    Ok(read(place, name, "key")?.lines().next().and_then(|line| line.strip_prefix("untrusted comment: ")).unwrap_or_default().to_owned())
}

/// A private key, with the password that lies beside it, or else with the one that somebody types.
fn open(place: &Path, name: &str) -> io::Result<SecretKey> {
    let text = SecretKeyBox::from_string(&read(place, name, "key")?).map_err(io::Error::other)?;
    let path = file(place, name, "password");
    let password = if path.is_file() {
        String::from_utf8(unprotect(&fs::read(path)?)?).map_err(|_| io::Error::other(format!("{name}.password is damaged")))?
    } else {
        rpassword::prompt_password(format!("Password of the {name} key: "))?
    };
    text.into_secret_key(Some(password)).map_err(io::Error::other)
}

fn fill(bytes: &mut [u8]) -> io::Result<()> {
    getrandom::fill(bytes).map_err(|error| io::Error::other(error.to_string()))
}

/// Takes every right to a folder and to what will be in it from everybody but this account.
fn only_for_me(folder: &Path) -> io::Result<()> {
    let tool = |name: &str| Command::new(Path::new(&std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join(name));
    let me = tool("whoami.exe").args(["/user", "/fo", "csv", "/nh"]).output()?;
    let me = String::from_utf8_lossy(&me.stdout).trim().rsplit(',').next().unwrap_or_default().trim_matches('"').to_owned();
    if !me.starts_with("S-1-") {
        return Err(io::Error::other("Windows doesn't say which account this is"));
    }
    let me = format!("*{me}");
    let rights = |change: &[&str]| -> io::Result<()> {
        let done = tool("icacls.exe").arg(folder).args(change).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
        if done.success() { Ok(()) } else { Err(io::Error::other("Windows didn't close the folder of the keys to others")) }
    };
    // A new folder whose parent hands nothing down has rights of its own for the system, the administrators and this account.
    rights(&["/inheritance:r", "/remove:g", "*S-1-5-18", "*S-1-5-32-544", &me])?;
    rights(&["/grant:r", &format!("{me}:(OI)(CI)F")])
}

/// Encrypts something so that only this account of Windows can read it.
fn protect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    data(bytes, true)
}

fn unprotect(bytes: &[u8]) -> io::Result<Vec<u8>> {
    data(bytes, false).map_err(|_| io::Error::other("Only the account of Windows that made this password can read it"))
}

#[allow(unsafe_code)]
fn data(bytes: &[u8], protects: bool) -> io::Result<Vec<u8>> {
    let given = CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into().map_err(io::Error::other)?, pbData: bytes.as_ptr().cast_mut() };
    let mut made = CRYPT_INTEGER_BLOB::default();
    // SAFETY: Windows only reads what is given, which lives until the call has ended. What it makes is copied and then freed once.
    unsafe {
        if protects {
            CryptProtectData(&given, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
        } else {
            CryptUnprotectData(&given, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
        }
        let copy = std::slice::from_raw_parts(made.pbData, made.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(made.pbData.cast())));
        Ok(copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_made_checked_and_get_a_password_of_their_own() {
        let folder = tempfile::tempdir().unwrap();
        let (to, copy) = (folder.path().join("test-signing"), folder.path().join("test-copy"));
        let public = make(&to, &copy, true).unwrap();
        assert_ne!(public[0], public[1]);
        assert_eq!((check(&to).unwrap(), check(&copy).unwrap()), (public.clone(), public.clone()));
        assert!(make(&to, &folder.path().join("other"), true).is_err(), "keys were replaced");
        // One account and nobody else, also for the files in it.
        for path in [to.clone(), to.join("main.key"), copy.join("spare.password")] {
            let rights = Command::new("icacls.exe").arg(&path).output().unwrap();
            let rights = String::from_utf8_lossy(&rights.stdout);
            assert_eq!(rights.matches(":(").count(), 1, "{rights}");
        }
        let password = unprotect(&fs::read(to.join("main.password")).unwrap()).unwrap();
        assert_eq!(password.len(), 64);
        for path in fs::read_dir(&to).unwrap().flatten() {
            assert!(!fs::read(path.path()).unwrap().windows(64).any(|part| part == password), "a password is readable");
        }

        // The archive for Linux has a signature of its own.
        let archive = folder.path().join("HexRS-5.0.0-linux-x64.tar.gz");
        fs::write(&archive, b"an archive").unwrap();
        let signature = folder.path().join("HexRS-5.0.0-linux-x64.tar.gz.minisig");
        let refusal = sign_file(&archive, &to, "main", false).unwrap_err().to_string();
        assert!(refusal.contains("made for a test") && !signature.exists(), "{refusal}");
        sign_file(&archive, &to, "main", true).unwrap();
        let signature = minisign_verify::Signature::decode(&fs::read_to_string(&signature).unwrap()).unwrap();
        let key = minisign_verify::PublicKey::from_base64(&public[0]).unwrap();
        assert!(key.verify(b"an archive", &signature, false).is_ok() && key.verify(b"another one", &signature, false).is_err());
        assert_eq!(signature.trusted_comment(), "file:HexRS-5.0.0-linux-x64.tar.gz");

        // Whatever is packed is searched for all of it.
        let packed = folder.path().join("packed/deep");
        fs::create_dir_all(&packed).unwrap();
        fs::write(packed.join("fine.txt"), &public[0]).unwrap();
        nothing_secret(&folder.path().join("packed"), Some(&to)).unwrap();
        let line = fs::read_to_string(to.join("spare.key")).unwrap().lines().nth(1).unwrap().to_owned();
        for secret in [&password[..], line.as_bytes(), &fs::read(to.join("main.password")).unwrap(), br"C:\Users\somebody\test-signing\"] {
            fs::write(packed.join("bad.bin"), [&[7; 70_000][..], secret, b"more"].concat()).unwrap();
            assert!(nothing_secret(&folder.path().join("packed"), Some(&to)).is_err(), "{}", String::from_utf8_lossy(secret));
        }
        fs::write(packed.join("bad.bin"), &line).unwrap();
        assert!(nothing_secret(&folder.path().join("packed"), None).is_err(), "any private key is known by how it begins");

        let places = [to.clone(), copy.clone()];
        assert!(own_password(&places, "too short").is_err() && to.join("main.password").is_file());
        own_password(&places, "a long one to remember").unwrap();
        for place in &places {
            assert!(!place.join("main.password").exists() && !place.join("spare.password").exists());
            for (name, public) in NAMES.iter().zip(&public) {
                let read = |password: &str| SecretKeyBox::from_string(&fs::read_to_string(file(place, name, "key")).unwrap()).unwrap().into_secret_key(Some(password.into()));
                let key = read("a long one to remember").unwrap();
                assert!(read("another one to remember").is_err());
                assert_eq!(minisign::PublicKey::from_secret_key(&key).unwrap().to_base64(), *public);
                assert_eq!(about(place, name).unwrap(), TEST);
            }
        }
    }
}
