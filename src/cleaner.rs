use crate::i18n::tr;
use crate::models::{is_protected_package_id, ModInfo};
use crate::steam::{unsubscribe_workshop_items, SteamPaths, Unsubscribed};

/// Moves a mod folder to the Windows Recycle Bin so the user can restore it.
/// Never falls back to permanent deletion.
pub fn move_mod_dir_to_trash(dir: &std::path::Path) -> Result<(), String> {
    // A link in Mods (SteamCMD puts one per mod): the link is removed; the files go to the
    // Recycle Bin only when they are SteamCMD's download, never someone else's folder.
    if let Ok(target) = std::fs::read_link(dir) {
        crate::fs_util::remove_dir_link(dir).map_err(|e| {
            crate::i18n::fmt(
                crate::i18n::text(crate::i18n::TranslationKey::SteamCmdLinkRemoveError),
                &[&dir.display().to_string(), &e.to_string()],
            )
        })?;
        let target = crate::steamcmd::plain_path(&target);
        if crate::steamcmd::is_steamcmd_item(&target) {
            return move_mod_dir_to_trash(&target);
        }
        return Ok(());
    }
    trash::delete(dir).map_err(|e| {
        tr!(
            "Не удалось переместить {} в Корзину: {}",
            "Could not move {} to the Recycle Bin: {}",
            "无法将 {} 移至回收站：{}",
            dir.display(),
            e
        )
    })
}

#[derive(Debug, Default)]
pub struct CleanResult {
    pub deleted_count: usize,
    pub unsubscribed_count: usize,
    pub failed_count: usize,
    pub errors: Vec<String>,
}

fn is_protected(m: &ModInfo) -> bool {
    is_protected_package_id(&m.package_id) || m.package_id.to_lowercase().starts_with("ludeon.rimworld")
}

/// Unsubscribes Workshop items in one Steam API session. A Workshop mod is only deleted
/// after this succeeds: otherwise Steam would simply download it again. Steam removes the
/// files itself once the returned hold is dropped: whoever moves them to the Recycle Bin
/// does that first.
fn unsubscribe(item_ids: &[&str], steam_paths: &SteamPaths) -> Result<Unsubscribed, String> {
    if item_ids.is_empty() {
        return Ok(Unsubscribed::default());
    }
    let dll = steam_paths.steam_dll_path.as_ref().ok_or_else(|| {
        tr!(
            "{} не найден, отписаться нельзя",
            "{} not found, can't unsubscribe",
            "找不到 {}，无法取消订阅",
            crate::platform::STEAM_API_LIB
        )
    })?;
    unsubscribe_workshop_items(dll, item_ids)
}

fn not_deleted_because(err: &str) -> String {
    tr!(
        "Отписка в Steam не удалась ({}). Моды из Workshop не удалены: иначе Steam скачает их обратно. Запустите Steam и повторите.",
        "Steam unsubscribe failed ({}). Workshop mods were not deleted: Steam would download them again. Start Steam and try again.", "Steam 取消订阅失败（{}）。创意工坊模组没有删除：否则 Steam 会重新下载它们。请启动 Steam 后重试。",
        err
    )
}

pub fn delete_translation_mods(mods_to_delete: &[&ModInfo], steam_paths: &SteamPaths) -> CleanResult {
    let mut result = CleanResult::default();

    let mut allowed: Vec<&ModInfo> = Vec::new();
    for m in mods_to_delete {
        if is_protected(m) {
            result.errors.push(tr!(
                "Защищённый мод '{}' нельзя удалить",
                "Protected mod '{}' can't be deleted",
                "受保护的模组「{}」不能删除",
                m.package_id
            ));
            result.failed_count += 1;
        } else if !m.is_translation_mod {
            result.errors.push(tr!(
                "Мод {} не перевод — не удалён",
                "Mod {} is not a translation — not deleted",
                "模组 {} 不是翻译 — 未删除",
                m.name
            ));
            result.failed_count += 1;
        } else {
            allowed.push(m);
        }
    }

    delete_allowed(allowed, steam_paths, &mut result);
    result
}

/// Unsubscribes from the Workshop mods among `mods_to_delete` and moves every folder to the
/// Recycle Bin. Official content is skipped with an error.
pub fn delete_mods(mods_to_delete: &[&ModInfo], steam_paths: &SteamPaths) -> CleanResult {
    let mut result = CleanResult::default();
    let allowed = without_protected(mods_to_delete, &mut result);
    delete_allowed(allowed, steam_paths, &mut result);
    result
}

/// Moves the mods' folders to the Recycle Bin and keeps their Workshop subscriptions:
/// the first half of a reinstall. Official content is skipped with an error.
pub fn trash_mods(mods: &[&ModInfo]) -> CleanResult {
    let mut result = CleanResult::default();
    let allowed = without_protected(mods, &mut result);
    trash_each(allowed, |_| true, &mut result);
    result
}

/// Unsubscribes from the Workshop mods in one Steam session; Steam removes their files
/// itself once the result's hold is dropped. Mods without a Workshop subscription are left alone.
pub fn unsubscribe_mods(mods: &[&ModInfo], steam_paths: &SteamPaths) -> Result<Unsubscribed, String> {
    let ids: Vec<&str> = mods
        .iter()
        .filter(|m| !is_protected(m))
        .filter_map(|m| m.steam_item_id.as_deref())
        .collect();
    unsubscribe(&ids, steam_paths)
}

fn without_protected<'a>(mods: &[&'a ModInfo], result: &mut CleanResult) -> Vec<&'a ModInfo> {
    let mut allowed = Vec::new();
    for m in mods {
        if is_protected(m) {
            result.errors.push(tr!(
                "Защищённый мод '{}' нельзя удалить",
                "Protected mod '{}' can't be deleted",
                "受保护的模组「{}」不能删除",
                m.package_id
            ));
            result.failed_count += 1;
        } else {
            allowed.push(*m);
        }
    }
    allowed
}

/// One Steam request for all Workshop mods, then their folders go to the Recycle Bin.
/// A Workshop mod stays when the unsubscribe failed.
fn delete_allowed(allowed: Vec<&ModInfo>, steam_paths: &SteamPaths, result: &mut CleanResult) {
    let steam_ids: Vec<&str> = allowed.iter().filter_map(|m| m.steam_item_id.as_deref()).collect();
    let unsubscribed = unsubscribe(&steam_ids, steam_paths).unwrap_or_else(|e| {
        result.errors.push(not_deleted_because(&e));
        Unsubscribed::default()
    });
    result.unsubscribed_count = unsubscribed.done.len();
    if !unsubscribed.left.is_empty() {
        result.errors.push(not_deleted_because(&unanswered()));
    }
    trash_each(allowed, |m| unsubscribed_from(m, &unsubscribed), result);
}

/// The mod has no Workshop subscription, or Steam has taken the unsubscribe.
fn unsubscribed_from(m: &ModInfo, unsubscribed: &Unsubscribed) -> bool {
    let Some(id) = m.steam_item_id.as_deref() else {
        return true;
    };
    id.trim().parse().is_ok_and(|id| unsubscribed.done.contains(&id))
}

fn unanswered() -> String {
    tr!("Steam не ответил", "Steam did not answer", "Steam 没有响应").to_string()
}

/// Moves each folder to the Recycle Bin; only those `may_delete` allows.
fn trash_each(allowed: Vec<&ModInfo>, may_delete: impl Fn(&ModInfo) -> bool, result: &mut CleanResult) {
    for m in allowed {
        if !may_delete(m) {
            result.failed_count += 1;
            continue;
        }
        if m.dir_path.is_dir() {
            match move_mod_dir_to_trash(&m.dir_path) {
                Ok(()) => result.deleted_count += 1,
                Err(e) => {
                    result.errors.push(e);
                    result.failed_count += 1;
                }
            }
        }
    }
}

/// Unsubscribes from one mod (if it comes from the Workshop) and moves its folder to the
/// Recycle Bin. Official content is never deleted.
pub fn unsubscribe_and_delete_single(m: &ModInfo, steam_paths: &SteamPaths) -> Result<(), String> {
    if is_protected(m) {
        return Err(tr!(
            "Защищённый мод '{}' нельзя удалить",
            "Protected mod '{}' can't be deleted",
            "受保护的模组「{}」不能删除",
            m.package_id
        ));
    }

    let item_id: Vec<&str> = m.steam_item_id.as_deref().into_iter().collect();
    let unsubscribed = unsubscribe(&item_id, steam_paths).map_err(|e| not_deleted_because(&e))?;
    if !unsubscribed_from(m, &unsubscribed) {
        return Err(not_deleted_because(&unanswered()));
    }

    if m.dir_path.is_dir() {
        move_mod_dir_to_trash(&m.dir_path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workshop_mod_is_kept_when_unsubscribe_is_impossible() {
        let dir = std::env::temp_dir().join(format!("rwmm_clean_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m = ModInfo {
            package_id: "someone.translation".into(),
            name: "Some Translation".into(),
            dir_path: dir.clone(),
            steam_item_id: Some("1234567890".into()),
            is_translation_mod: true,
            ..Default::default()
        };
        let no_steam = SteamPaths::default();

        assert!(unsubscribe_and_delete_single(&m, &no_steam).is_err());
        let res = delete_translation_mods(&[&m], &no_steam);
        assert_eq!((res.deleted_count, res.failed_count), (0, 1));
        let res = delete_mods(&[&m], &no_steam);
        assert_eq!((res.deleted_count, res.failed_count), (0, 1));
        assert!(dir.is_dir(), "folder must stay when Steam can't unsubscribe");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_mods_skips_core_and_dlc() {
        let core = ModInfo {
            package_id: "Ludeon.RimWorld.Royalty".into(),
            name: "Royalty".into(),
            ..Default::default()
        };
        let res = delete_mods(&[&core], &SteamPaths::default());
        assert_eq!((res.deleted_count, res.failed_count, res.errors.len()), (0, 1, 1));
    }
}
