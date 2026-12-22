/// commands.rs — Commandes Tauri exposées au frontend.

use crate::{
    image_processor::{
        apply_mask, encode_base64_png, encode_png, load_image, load_image_from_bytes,
        original_preview_data_url, BackgroundColor,
    },
    ml_engine,
    path_guard::check_write_target,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

// ─── Stockage de l'image clipboard originale (pour retraitement fond) ─────────

static CLIPBOARD_ORIGINAL: OnceLock<Mutex<Option<Vec<u8>>>> = OnceLock::new();

fn clipboard_store() -> &'static Mutex<Option<Vec<u8>>> {
    CLIPBOARD_ORIGINAL.get_or_init(|| Mutex::new(None))
}

// ─── Types partagés ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessOptions {
    pub background: BackgroundColor,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchProgress {
    pub index: usize,
    pub total: usize,
    pub name: String,
    pub result_data_url: Option<String>,
    pub error: Option<String>,
}

/// Résultat commun original + résultat pour le split-preview.
#[derive(Debug, Serialize)]
pub struct ProcessResult {
    pub original_data_url: String,
    pub result_data_url: String,
}

// ─── Helper : init modèle ─────────────────────────────────────────────────────

fn ensure_model(app: &AppHandle) -> Result<(), String> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|e| format!("Répertoire resources introuvable : {e}"))?;

    let model_path = resource_dir.join("model.onnx");

    ml_engine::init_model(&model_path).map_err(|e| e.to_string())
}

// ─── Commandes ────────────────────────────────────────────────────────────────

/// Entrées image seulement (même liste que ACCEPTED_EXTENSIONS du front) : le résultat revient en data-URL à
/// l'interface, la commande ne doit pas servir à lire n'importe quel fichier.
fn check_image_input(path: &std::path::Path) -> Result<(), String> {
    const OK: &[&str] = &["png", "jpg", "jpeg", "webp", "svg", "bmp", "gif", "tif", "tiff", "ico",
        "tga", "pnm", "pbm", "pgm", "ppm", "hdr", "ff", "qoi"];
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if OK.contains(&ext.as_str()) { Ok(()) } else { Err(format!("Format non pris en charge : .{ext}")) }
}

#[tauri::command]
pub async fn process_single_image(
    app: AppHandle,
    path: String,
    options: ProcessOptions,
) -> Result<ProcessResult, String> {
    ensure_model(&app)?;

    let file_path = PathBuf::from(&path);
    check_image_input(&file_path)?;
    if !file_path.exists() {
        return Err(format!("Fichier introuvable : {path}"));
    }

    let original_data_url = original_preview_data_url(&file_path).map_err(|e| e.to_string())?;

    let img = load_image(&file_path).map_err(|e| e.to_string())?;
    let mask = ml_engine::run_inference(&img).map_err(|e| e.to_string())?;
    let result_img = apply_mask(&img, &mask, &options.background);
    let result_data_url = encode_base64_png(&result_img).map_err(|e| e.to_string())?;

    Ok(ProcessResult { original_data_url, result_data_url })
}

#[tauri::command]
pub async fn process_batch_images(
    app: AppHandle,
    paths: Vec<String>,
    options: ProcessOptions,
) -> Result<(), String> {
    ensure_model(&app)?;

    let total = paths.len();
    for (index, path_str) in paths.iter().enumerate() {
        let file_path = PathBuf::from(path_str);
        let name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("inconnu")
            .to_string();

        let progress = match check_image_input(&file_path).map_err(anyhow::Error::msg).and_then(|_| process_one_file(&file_path, &options)) {
            Ok(data_url) => BatchProgress {
                index,
                total,
                name,
                result_data_url: Some(data_url),
                error: None,
            },
            Err(e) => BatchProgress {
                index,
                total,
                name,
                result_data_url: None,
                error: Some(e.to_string()),
            },
        };

        let _ = app.emit("batch-progress", &progress);
    }

    Ok(())
}

fn process_one_file(path: &Path, options: &ProcessOptions) -> anyhow::Result<String> {
    let img = load_image(path)?;
    let mask = ml_engine::run_inference(&img)?;
    let result = apply_mask(&img, &mask, &options.background);
    encode_base64_png(&result).map_err(Into::into)
}

/// Lit l'image depuis le presse-papier, la traite, et retourne
/// original + résultat pour afficher le split-preview correct.
#[tauri::command]
pub async fn process_clipboard_image(
    app: AppHandle,
    options: ProcessOptions,
) -> Result<ProcessResult, String> {
    ensure_model(&app)?;

    let bytes = tokio::task::spawn_blocking(|| -> Result<Vec<u8>, String> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|e| format!("Clipboard init : {e}"))?;

        let img_data = clipboard
            .get_image()
            .map_err(|e| format!("Pas d'image dans le presse-papier : {e}"))?;

        let rgba = image::RgbaImage::from_raw(
            img_data.width as u32,
            img_data.height as u32,
            img_data.bytes.into_owned(),
        )
        .ok_or_else(|| "Buffer clipboard invalide".to_string())?;

        let dyn_img = image::DynamicImage::ImageRgba8(rgba);
        encode_png(&dyn_img).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    // Data URL de l'original pour le split-preview côté "Avant"
    let original_data_url = format!("data:image/png;base64,{}", STANDARD.encode(&bytes));

    // Mémorise les bytes originaux pour retraitement si le fond change
    {
        let mut store = clipboard_store().lock().unwrap_or_else(|e| e.into_inner());
        *store = Some(bytes.clone());
    }

    let img = load_image_from_bytes(&bytes).map_err(|e| e.to_string())?;
    let mask = ml_engine::run_inference(&img).map_err(|e| e.to_string())?;
    let result_img = apply_mask(&img, &mask, &options.background);
    let result_data_url = encode_base64_png(&result_img).map_err(|e| e.to_string())?;

    Ok(ProcessResult { original_data_url, result_data_url })
}

/// Retraite l'image clipboard mémorisée avec un nouveau fond (sans relire le presse-papier).
#[tauri::command]
pub async fn reprocess_clipboard_image(
    app: AppHandle,
    options: ProcessOptions,
) -> Result<String, String> {
    ensure_model(&app)?;

    let bytes = {
        let store = clipboard_store().lock().unwrap_or_else(|e| e.into_inner());
        store.clone().ok_or_else(|| "Aucune image clipboard mémorisée".to_string())?
    };

    let img = load_image_from_bytes(&bytes).map_err(|e| e.to_string())?;
    let mask = ml_engine::run_inference(&img).map_err(|e| e.to_string())?;
    let result = apply_mask(&img, &mask, &options.background);

    encode_base64_png(&result).map_err(|e| e.to_string())
}

/// Libère la mémoire du cache clipboard (appelé au reset).
#[tauri::command]
pub async fn clear_clipboard_cache() -> Result<(), String> {
    let mut store = clipboard_store().lock().unwrap_or_else(|e| e.into_inner());
    *store = None;
    Ok(())
}

/// Copie un résultat PNG (base64 data URL) dans le presse-papier.
#[tauri::command]
pub async fn copy_result_to_clipboard(data_url: String) -> Result<(), String> {
    let b64 = data_url
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(&data_url);

    let png_bytes = STANDARD.decode(b64).map_err(|e| e.to_string())?;

    let img = image::load_from_memory(&png_bytes).map_err(|e| e.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|e| format!("Clipboard init : {e}"))?;

        let img_data = arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: std::borrow::Cow::Owned(rgba.into_raw()),
        };
        clipboard.set_image(img_data).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Extrait les octets d'une data URL image base64 : préfixe exigé, base64 strict.
fn decode_image_data_url(data_url: &str) -> Result<Vec<u8>, String> {
    let b64 = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/webp;base64,"]
        .iter()
        .find_map(|p| data_url.strip_prefix(p))
        .ok_or("Données refusées : data URL image base64 attendue")?;
    STANDARD.decode(b64).map_err(|e| format!("Base64 invalide : {e}"))
}

/// Sauvegarde un résultat (base64 data URL) vers un fichier image.
/// Écriture directe des bytes — pas de double décodage/réencodage.
#[tauri::command]
pub async fn save_result_to_file(data_url: String, dest_path: String) -> Result<(), String> {
    let dest = Path::new(&dest_path);
    let ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !["png", "jpg", "jpeg", "webp"].contains(&ext.as_str()) {
        return Err("Extension refusée : png, jpg, jpeg ou webp attendu".to_string());
    }
    let dest = check_write_target(dest)?;
    let bytes = decode_image_data_url(&data_url)?;
    std::fs::write(&dest, &bytes).map_err(|e| e.to_string())
}

/// Sanitise un composant de nom de fichier : supprime les caractères dangereux Windows/POSIX.
fn sanitize_filename(name: &str) -> String {
    let s = name
        .replace('\0', "")
        .replace('/', "_")
        .replace('\\', "_")
        .replace(':', "_")
        .replace('*', "_")
        .replace('?', "_")
        .replace('"', "_")
        .replace('<', "_")
        .replace('>', "_")
        .replace('|', "_")
        .replace("..", "");

    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "output".to_string() } else { s }
}

/// Sauvegarde plusieurs résultats dans un dossier (écriture directe, sans double décodage).
#[tauri::command]
pub async fn save_batch_to_folder(
    items: Vec<(String, String)>, // (nom_fichier, data_url)
    folder: String,
) -> Result<(), String> {
    let folder_path = PathBuf::from(&folder);

    // Valider AVANT de créer quoi que ce soit
    let canonical_folder = check_write_target(&folder_path)?;
    std::fs::create_dir_all(&canonical_folder).map_err(|e| e.to_string())?;

    for (name, data_url) in items {
        // Sanitiser le nom de fichier pour éviter path traversal dans le nom
        let stem = sanitize_filename(
            &PathBuf::from(&name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("output")
                .to_string()
        );

        let png_bytes = decode_image_data_url(&data_url)?;

        let dest = canonical_folder.join(format!("{stem}_nobg.png"));
        std::fs::write(&dest, &png_bytes).map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// Vérifie que le modèle est présent.
#[tauri::command]
pub async fn check_model(app: AppHandle) -> Result<String, String> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|e| e.to_string())?;

    let model_path = resource_dir.join("model.onnx");
    if model_path.exists() {
        Ok(model_path.to_string_lossy().to_string())
    } else {
        Err(format!(
            "Modèle IA introuvable ({}). Réinstallez PureRemove ou, en version portable, gardez model.onnx à côté de l'exécutable.",
            model_path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_url_strict() {
        assert_eq!(decode_image_data_url("data:image/png;base64,QUJD").unwrap(), b"ABC");
        assert!(decode_image_data_url("QUJD").is_err());
        assert!(decode_image_data_url("data:text/plain;base64,QUJD").is_err());
        assert!(decode_image_data_url("data:image/png;base64,@@@").is_err());
    }

    #[test]
    fn save_refuses_bad_extension() {
        let dest = std::env::temp_dir().join("pr_evil.bat").to_string_lossy().to_string();
        let r = tauri::async_runtime::block_on(save_result_to_file("data:image/png;base64,QUJD".into(), dest));
        assert!(r.is_err());
    }
}
