use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() {
    println!("用法: yimi-appimport <AppImage> [--system] [--replace]");
    println!("       yimi-appimport --remove <id>");
    println!("       yimi-appimport --check-update <id>");
    println!("       yimi-appimport --update <id>");
    println!("       yimi-appimport --check-updates [--json]");
    println!("       yimi-appimport --trust-key <pem> --key-id <id> [--system]");
    println!("       yimi-appimport --untrust-key <id> [--system]");
    println!("       yimi-appimport --revoke-key <id> [--system]");
    println!("       yimi-appimport --unrevoke-key <id> [--system]");
    println!("       yimi-appimport --list-trusted-keys");
    println!("默认导入到 ~/Applications；--system 需要 root，导入到 /Applications。");
    println!("--replace 会替换同 ID 的已有 .iapp。");
    println!("--remove 删除 .iapp；系统级应用需要 root（Settings 通过 pkexec 调用）。");
    println!("--check-update 读取应用的 update_url JSON 清单并比较版本。");
    println!("--check-updates 批量检查所有带 update_url 的 .iapp，并写入更新状态缓存。");
    println!("--update 验证清单 Ed25519 签名、下载、校验 SHA-256 后替换同 ID 的 .iapp；");
    println!("         清单必须带 download_url/sha256/signature/key_id。");
    println!("--trust-key 安装/替换 Ed25519 更新公钥；--untrust-key 删除信任；--revoke-key 持久吊销 key_id；");
    println!("--unrevoke-key 解除吊销；--list-trusted-keys 列出用户/系统公钥及吊销状态。");
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut source: Option<PathBuf> = None;
    let mut remove: Option<String> = None;
    let mut check_id: Option<String> = None;
    let mut update_id: Option<String> = None;
    let mut check_all = false;
    let mut json = false;
    let mut trust_key: Option<PathBuf> = None;
    let mut key_id: Option<String> = None;
    let mut untrust_id: Option<String> = None;
    let mut revoke_id: Option<String> = None;
    let mut unrevoke_id: Option<String> = None;
    let mut list_trusted = false;
    let mut system = false;
    let mut replace = false;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--system" => system = true,
            "--replace" => replace = true,
            "--remove" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--remove 需要一个应用 ID，例如 iapp:dev.zed.Zed");
                    return ExitCode::from(2);
                };
                remove = Some(id);
                index += 1;
            }
            "--check-update" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--check-update 需要一个应用 ID，例如 iapp:dev.zed.Zed");
                    return ExitCode::from(2);
                };
                check_id = Some(id);
                index += 1;
            }
            "--update" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--update 需要一个应用 ID，例如 iapp:dev.zed.Zed");
                    return ExitCode::from(2);
                };
                update_id = Some(id);
                index += 1;
            }
            "--check-updates" => check_all = true,
            "--json" => json = true,
            "--trust-key" => {
                let Some(path) = args.get(index + 1).cloned() else {
                    eprintln!("--trust-key 需要一个 PEM 公钥路径");
                    return ExitCode::from(2);
                };
                trust_key = Some(PathBuf::from(path));
                index += 1;
            }
            "--key-id" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--key-id 需要一个 key_id，例如 yimi-release");
                    return ExitCode::from(2);
                };
                key_id = Some(id);
                index += 1;
            }
            "--untrust-key" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--untrust-key 需要一个 key_id");
                    return ExitCode::from(2);
                };
                untrust_id = Some(id);
                index += 1;
            }
            "--revoke-key" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--revoke-key 需要一个 key_id");
                    return ExitCode::from(2);
                };
                revoke_id = Some(id);
                index += 1;
            }
            "--unrevoke-key" => {
                let Some(id) = args.get(index + 1).cloned() else {
                    eprintln!("--unrevoke-key 需要一个 key_id");
                    return ExitCode::from(2);
                };
                unrevoke_id = Some(id);
                index += 1;
            }
            "--list-trusted-keys" => list_trusted = true,
            "--help" | "-h" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("未知选项: {other}");
                return ExitCode::from(2);
            }
            other => source = Some(PathBuf::from(other)),
        }
        index += 1;
    }

    let key_action = trust_key.is_some()
        || key_id.is_some()
        || untrust_id.is_some()
        || revoke_id.is_some()
        || unrevoke_id.is_some()
        || list_trusted;
    if json && !check_all {
        eprintln!("--json 只能和 --check-updates 一起使用");
        return ExitCode::from(2);
    }
    if key_action {
        if source.is_some()
            || remove.is_some()
            || check_id.is_some()
            || update_id.is_some()
            || check_all
            || json
            || replace
        {
            eprintln!("密钥管理选项不能和 AppImage 路径、--remove、--check-update、--update、--replace 同时使用");
            return ExitCode::from(2);
        }
        if list_trusted {
            if trust_key.is_some()
                || key_id.is_some()
                || untrust_id.is_some()
                || revoke_id.is_some()
                || unrevoke_id.is_some()
            {
                eprintln!("--list-trusted-keys 不能和其他密钥操作同时使用");
                return ExitCode::from(2);
            }
            let keys = yimi_app_import::list_trusted_keys();
            if keys.is_empty() {
                println!("没有受信任的更新公钥。");
            } else {
                for key in keys {
                    let scope = if key.system { "系统" } else { "用户" };
                    let status = if key.revoked { "已吊销" } else { "有效" };
                    println!(
                        "{}\t{}\t{}\t{}",
                        key.key_id,
                        scope,
                        status,
                        key.path.display()
                    );
                }
            }
            return ExitCode::SUCCESS;
        }
        if let Some(id) = revoke_id {
            if trust_key.is_some()
                || key_id.is_some()
                || untrust_id.is_some()
                || unrevoke_id.is_some()
            {
                eprintln!("--revoke-key 不能和其他密钥操作同时使用");
                return ExitCode::from(2);
            }
            return match yimi_app_import::revoke_trusted_key(&id, system) {
                Ok(()) => {
                    println!("已吊销更新公钥: {id}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("吊销更新公钥失败: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        if let Some(id) = unrevoke_id {
            if trust_key.is_some()
                || key_id.is_some()
                || untrust_id.is_some()
                || revoke_id.is_some()
            {
                eprintln!("--unrevoke-key 不能和其他密钥操作同时使用");
                return ExitCode::from(2);
            }
            return match yimi_app_import::unrevoke_trusted_key(&id, system) {
                Ok(()) => {
                    println!("已解除更新公钥吊销: {id}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("解除更新公钥吊销失败: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        if let Some(source) = trust_key {
            if untrust_id.is_some() {
                eprintln!("--trust-key 不能和 --untrust-key 同时使用");
                return ExitCode::from(2);
            }
            if revoke_id.is_some() || unrevoke_id.is_some() {
                eprintln!("--trust-key 不能和吊销操作同时使用");
                return ExitCode::from(2);
            }
            let Some(id) = key_id else {
                eprintln!("--trust-key 必须和 --key-id 一起使用");
                return ExitCode::from(2);
            };
            return match yimi_app_import::install_trusted_key(&source, &id, system) {
                Ok(path) => {
                    println!("已信任更新公钥: {id}");
                    println!("路径: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("安装信任公钥失败: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        if let Some(id) = untrust_id {
            if key_id.is_some() || revoke_id.is_some() || unrevoke_id.is_some() {
                eprintln!("--untrust-key 不能和其他密钥操作同时使用");
                return ExitCode::from(2);
            }
            return match yimi_app_import::remove_trusted_key(&id, system) {
                Ok(()) => {
                    println!("已移除信任公钥: {id}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("移除信任公钥失败: {err}");
                    ExitCode::FAILURE
                }
            };
        }
        eprintln!("--key-id 必须和 --trust-key 一起使用");
        return ExitCode::from(2);
    }

    if check_all {
        if source.is_some()
            || remove.is_some()
            || check_id.is_some()
            || update_id.is_some()
            || replace
        {
            eprintln!("--check-updates 不能和其他 AppImage/更新操作同时使用");
            return ExitCode::from(2);
        }
        return match yimi_app_import::check_all_updates() {
            Ok(status) => {
                if json {
                    match serde_json::to_string_pretty(&status) {
                        Ok(text) => println!("{text}"),
                        Err(err) => {
                            eprintln!("序列化更新状态失败: {err}");
                            return ExitCode::FAILURE;
                        }
                    }
                } else {
                    if status.results.is_empty() {
                        println!("没有需要检查的 .iapp 应用。");
                    }
                    for result in &status.results {
                        if let Some(info) = &result.update {
                            if info.available {
                                println!(
                                    "可更新: {} {} -> {}",
                                    result.name, info.current_version, info.latest_version
                                );
                                if !info.download_url.is_empty() {
                                    println!("  下载: {}", info.download_url);
                                }
                                println!(
                                    "  签名: {}",
                                    if info.signature_verified {
                                        format!("已验证 ({})", info.signature_key)
                                    } else {
                                        "未签名（禁止自动更新）".to_string()
                                    }
                                );
                                if !info.next_key_id.is_empty() {
                                    println!("  轮换公钥: {}", info.next_key_id);
                                }
                            } else {
                                println!("已是最新: {} {}", result.name, info.latest_version);
                            }
                        } else if let Some(err) = &result.error {
                            println!("检查失败: {}: {err}", result.name);
                        }
                    }
                    println!(
                        "检查时间: {}，共 {} 个应用",
                        status.checked_at,
                        status.results.len()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("批量检查更新失败: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(id) = update_id {
        if source.is_some() || remove.is_some() || check_id.is_some() || check_all {
            eprintln!(
                "--update 不能和 AppImage 路径、--remove、--check-update、--check-updates 同时使用"
            );
            return ExitCode::from(2);
        }
        return match yimi_app_import::update_app(&id, true) {
            Ok(app) => {
                println!("已更新: {} -> v{}", app.id, app.version);
                println!("路径: {}", app.path.display());
                println!("下载缓存: {}", app.source_path.display());
                if let Some(key) = &app.rotated_key {
                    println!("已轮换签名公钥: {key}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("更新失败: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(id) = remove {
        if source.is_some() {
            eprintln!("--remove 不能和 AppImage 路径同时使用");
            return ExitCode::from(2);
        }
        if check_id.is_some() {
            eprintln!("--remove 和 --check-update 不能同时使用");
            return ExitCode::from(2);
        }
        return match yimi_app_import::remove_app(&id, true) {
            Ok(()) => {
                println!("已卸载: {id}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("卸载失败: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(id) = check_id {
        if source.is_some() || check_all {
            eprintln!("--check-update 不能和 AppImage 路径、--check-updates 同时使用");
            return ExitCode::from(2);
        }
        let Some(app) = yimi_app_import::list_installed()
            .into_iter()
            .find(|app| app.id == id)
        else {
            eprintln!("找不到应用: {id}");
            return ExitCode::FAILURE;
        };
        return match yimi_app_import::check_update(&app) {
            Ok(info) if info.available => {
                let current = if info.current_version.is_empty() {
                    "未标记版本"
                } else {
                    &info.current_version
                };
                println!("可更新: {current} -> {}", info.latest_version);
                if !info.download_url.is_empty() {
                    println!("下载: {}", info.download_url);
                }
                if !info.sha256.is_empty() {
                    println!("SHA-256: {}", info.sha256);
                }
                if !info.notes.is_empty() {
                    println!("说明: {}", info.notes);
                }
                println!(
                    "签名: {}",
                    if info.signature_verified {
                        format!("已验证 ({})", info.signature_key)
                    } else {
                        "未签名（禁止自动更新）".to_string()
                    }
                );
                if !info.next_key_id.is_empty() {
                    println!("轮换公钥: {}", info.next_key_id);
                }
                ExitCode::SUCCESS
            }
            Ok(info) => {
                let current = if info.current_version.is_empty() {
                    &info.latest_version
                } else {
                    &info.current_version
                };
                println!("已是最新版本: {current}");
                println!(
                    "签名: {}",
                    if info.signature_verified {
                        format!("已验证 ({})", info.signature_key)
                    } else {
                        "未签名".to_string()
                    }
                );
                if !info.next_key_id.is_empty() {
                    println!("轮换公钥: {}", info.next_key_id);
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("检查更新失败: {err}");
                ExitCode::FAILURE
            }
        };
    }

    let Some(source) = source else {
        eprintln!("用法: yimi-appimport <AppImage> [--system] [--replace]");
        eprintln!("       yimi-appimport --remove <id>");
        eprintln!("       yimi-appimport --check-update <id>");
        eprintln!("       yimi-appimport --update <id>");
        eprintln!("       yimi-appimport --check-updates [--json]");
        eprintln!("       yimi-appimport --trust-key <pem> --key-id <id> [--system]");
        eprintln!("       yimi-appimport --untrust-key <id> [--system]");
        eprintln!("       yimi-appimport --list-trusted-keys");
        return ExitCode::from(2);
    };

    let result = if replace {
        yimi_app_import::import_appimage_replace(&source, system)
    } else {
        yimi_app_import::import_appimage(&source, system)
    };
    match result {
        Ok(app) => {
            println!("已导入: {}", app.id);
            println!("路径: {}", app.path.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("导入失败: {err}");
            ExitCode::FAILURE
        }
    }
}
