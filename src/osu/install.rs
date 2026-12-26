//! Descobre onde o osu! stable está instalado.

use std::path::{Path, PathBuf};

use winreg::enums::HKEY_CLASSES_ROOT;
use winreg::RegKey;

/// Chaves que o osu! stable registra ao se associar aos arquivos .osz/.osk.
/// O lazer usa outros nomes, então não há risco de confundir os dois.
const REGISTRY_KEYS: [&str; 2] = [
    r"osustable.File.osz\shell\open\command",
    r"osustable.File.osk\shell\open\command",
];

/// Procura, em ordem: variável `OSU_PATH`, registro do Windows e a pasta
/// padrão `%LOCALAPPDATA%\osu!`. Só aceita pastas que tenham o `osu!.exe`.
pub fn find() -> Option<PathBuf> {
    let from_env = std::env::var_os("OSU_PATH").map(PathBuf::from);
    let from_registry = REGISTRY_KEYS.iter().filter_map(|key| registry_dir(key));
    let default = std::env::var_os("LOCALAPPDATA").map(|dir| Path::new(&dir).join("osu!"));

    from_env
        .into_iter()
        .chain(from_registry)
        .chain(default)
        .find(|dir| dir.join("osu!.exe").is_file())
}

fn registry_dir(key: &str) -> Option<PathBuf> {
    let command: String = RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(key)
        .ok()?
        .get_value("")
        .ok()?;
    dir_from_command(&command)
}

/// Extrai a pasta de um comando no formato `"G:\osu\osu!.exe" "%1"`.
fn dir_from_command(command: &str) -> Option<PathBuf> {
    let exe = command.strip_prefix('"')?.split('"').next()?;
    Path::new(exe).parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_dir_from_registry_command() {
        assert_eq!(
            dir_from_command(r#""D:\My Games\osu!\osu!.exe" "%1""#),
            Some(PathBuf::from(r"D:\My Games\osu!"))
        );
    }

    #[test]
    fn ignores_unquoted_command() {
        assert_eq!(dir_from_command(r"C:\osu\osu!.exe %1"), None);
    }
}
