use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use zip::ZipArchive;

use crate::db::repo_archive_order::OrderPage;
use crate::error::{AppError, AppResult};
use crate::media::import_collect::{archive_page_size, MAX_IMPORT_FILES};
use crate::media::import_name::{decode_with_code_page, try_decode_entry_name};
use crate::media::importer::{is_ignored_archive_entry, is_supported_image};

const CENTRAL_HEADER: [u8; 4] = *b"PK\x01\x02";
const SORT_LABELS: [&str; 4] = [
    "按当前导入规则",
    "按 UTF-8",
    "按 Shift-JIS（CP932）",
    "按 GBK",
];

struct CentralEntry {
    offset: u64,
    utf8: bool,
    raw_name: Vec<u8>,
}

struct ArchiveEntry {
    index: usize,
    legacy: String,
    imported: String,
    sort_names: [Option<String>; 4],
}

pub(super) struct SortChoice {
    pub label: &'static str,
    /// 从新顺序到当前章节中位置的映射，名称按同一顺序排列。
    pub order: Vec<usize>,
    pub names: Vec<String>,
}

pub(super) struct ArchiveScan {
    pub confident: bool,
    pub choices: Vec<SortChoice>,
}

pub(super) fn open_source(path: &Path) -> AppResult<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 允许读图，在本次检查和提交期间阻止外部写入或替换这个文件。
        const FILE_SHARE_READ: u32 = 1;
        opts.share_mode(FILE_SHARE_READ);
    }
    Ok(opts.open(path)?)
}

fn blocked(message: &str) -> AppError {
    AppError::Validation(message.into())
}

/// zip 的名称索引会合并重名项。对照原始中央目录，确保索引没有隐藏条目。
fn read_central_entries(file: &mut File, start: u64, count: usize) -> AppResult<Vec<CentralEntry>> {
    file.seek(SeekFrom::Start(start))?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let offset = file.stream_position()?;
        let mut header = [0_u8; 46];
        file.read_exact(&mut header)?;
        if header[..4] != CENTRAL_HEADER {
            return Err(blocked("压缩包的中央目录与条目索引不一致"));
        }
        let word = |index| u16::from_le_bytes([header[index], header[index + 1]]);
        let mut raw_name = vec![0; usize::from(word(28))];
        file.read_exact(&mut raw_name)?;
        file.seek(SeekFrom::Current(i64::from(word(30)) + i64::from(word(32))))?;
        entries.push(CentralEntry {
            offset,
            utf8: word(8) & (1 << 11) != 0,
            raw_name,
        });
    }
    let mut end = [0_u8; 4];
    file.read_exact(&mut end)?;
    if end == CENTRAL_HEADER {
        return Err(blocked("压缩包内有重名条目，无法唯一匹配页面"));
    }
    if !matches!(&end, b"PK\x05\x06" | b"PK\x06\x06" | b"PK\x05\x05") {
        return Err(blocked("压缩包的中央目录边界无法确认"));
    }
    Ok(entries)
}

fn is_page_name(name: &str) -> bool {
    !is_ignored_archive_entry(name) && is_supported_image(Path::new(name))
}

fn sort_names(
    legacy: &str,
    raw: &[u8],
    imported: Option<String>,
    trusted: bool,
) -> [Option<String>; 4] {
    if trusted || raw.is_ascii() {
        return std::array::from_fn(|_| Some(legacy.to_owned()));
    }
    [
        imported,
        std::str::from_utf8(raw).ok().map(str::to_owned),
        decode_with_code_page(raw, 932),
        decode_with_code_page(raw, 936),
    ]
    .map(|name| name.filter(|name| is_page_name(name) && !name.chars().any(char::is_control)))
}

fn archive_entries(
    file: &mut File,
    archive: &mut ZipArchive<File>,
) -> AppResult<Vec<ArchiveEntry>> {
    let central = read_central_entries(file, archive.central_directory_start(), archive.len())?;
    let mut pages = Vec::new();
    for (index, header) in central.into_iter().enumerate() {
        let entry = archive.by_index_raw(index)?;
        if entry.central_header_start() != header.offset {
            return Err(blocked("压缩包条目位置不一致，无法唯一匹配页面"));
        }
        if entry.is_dir() {
            continue;
        }
        let legacy = entry.name();
        let raw = entry.name_raw();
        let preferred = try_decode_entry_name(raw);
        let imported = preferred.as_deref().unwrap_or(legacy);
        if !is_page_name(legacy) && !is_page_name(imported) {
            continue;
        }
        if pages.len() == MAX_IMPORT_FILES {
            return Err(blocked("压缩包图片超过导入上限，无法检查页序"));
        }
        if header.utf8 && std::str::from_utf8(raw).is_err() {
            return Err(blocked("压缩包包含无效的 UTF-8 条目名，请核对来源"));
        }
        let trusted = header.utf8 || raw != header.raw_name || legacy.as_bytes() == raw;
        pages.push(ArchiveEntry {
            index,
            legacy: legacy.to_owned(),
            imported: imported.to_owned(),
            sort_names: sort_names(legacy, raw, preferred, trusted),
        });
    }
    Ok(pages)
}

fn sorted<'a>(names: impl Iterator<Item = Option<&'a str>>) -> Option<Vec<(usize, &'a str)>> {
    let mut ordered: Vec<_> = names
        .enumerate()
        .map(|(i, name)| name.map(|name| (i, name)))
        .collect::<Option<_>>()?;
    ordered.sort_by(|a, b| natord::compare(a.1, b.1));
    if ordered
        .windows(2)
        .any(|pair| natord::compare(pair[0].1, pair[1].1) == Ordering::Equal)
    {
        return None;
    }
    Some(ordered)
}

fn matches_current_import(
    archive: &ZipArchive<File>,
    entries: &[ArchiveEntry],
    pages: &[&OrderPage],
) -> bool {
    let imported: Vec<_> = entries
        .iter()
        .filter(|entry| is_page_name(&entry.imported))
        .collect();
    let Some(order) = sorted(imported.iter().map(|entry| Some(entry.imported.as_str()))) else {
        return false;
    };
    order.len() == pages.len()
        && order.iter().zip(pages).all(|((index, name), page)| {
            *name == page.rel_path
                && archive
                    .index_for_name(name)
                    .is_none_or(|found| found == imported[*index].index)
        })
}

pub(super) fn inspect(file: &mut File, pages: &[&OrderPage]) -> AppResult<ArchiveScan> {
    let mut archive = ZipArchive::new(file.try_clone()?)?;
    let entries = archive_entries(file, &mut archive)?;
    let legacy: HashMap<_, _> = entries
        .iter()
        .filter(|entry| is_page_name(&entry.legacy))
        .map(|entry| (entry.legacy.as_str(), entry))
        .collect();
    // 用库内原有读图键匹配条目，再用新名称计算排序。即使两种解码相撞也不会改读图键。
    let matched: Option<Vec<_>> = pages
        .iter()
        .map(|page| legacy.get(page.rel_path.as_str()).copied())
        .collect();
    let Some(matched) = matched else {
        return if matches_current_import(&archive, &entries, pages) {
            Ok(ArchiveScan {
                confident: true,
                choices: Vec::new(),
            })
        } else {
            Err(blocked("现存页记录与原压缩包无法完整匹配，请核对来源"))
        };
    };
    let mut indices: Vec<_> = matched.iter().map(|entry| entry.index).collect();
    indices.sort_unstable();
    indices.dedup();
    if indices.len() != pages.len() || legacy.len() != pages.len() {
        return Err(blocked(
            "现存页记录与原压缩包条目不能一对一对应，请核对来源",
        ));
    }

    let mut distinct: Vec<SortChoice> = Vec::new();
    for (mode, label) in SORT_LABELS.into_iter().enumerate() {
        let Some(ordered) = sorted(
            matched
                .iter()
                .map(|entry| entry.sort_names[mode].as_deref()),
        ) else {
            continue;
        };
        let (order, names): (Vec<_>, Vec<_>) = ordered
            .into_iter()
            .map(|(i, name)| (i, name.to_owned()))
            .unzip();
        if !distinct.iter().any(|choice| choice.order == order) {
            distinct.push(SortChoice {
                label,
                order,
                names,
            });
        }
    }
    if distinct.is_empty() {
        return Err(blocked("无法得到完整且无重名的解码页序，请核对来源"));
    }
    let legacy_sequence = matched.windows(2).all(|pair| {
        natord::compare(&pair[0].legacy, &pair[1].legacy).then(pair[0].index.cmp(&pair[1].index))
            != Ordering::Greater
    });
    let confident = legacy_sequence && distinct.len() == 1;
    distinct.retain(|choice| choice.order.iter().copied().ne(0..pages.len()));
    if !distinct.is_empty() {
        for (page, matched) in pages.iter().zip(matched) {
            let dims = archive_page_size(archive.by_index(matched.index)?);
            if dims.is_none()
                || (page.width > 0 && page.height > 0 && dims != Some((page.width, page.height)))
            {
                return Err(blocked("原压缩包的图像不可读取或尺寸与导入记录不符"));
            }
        }
    }
    Ok(ArchiveScan {
        confident,
        choices: distinct,
    })
}
