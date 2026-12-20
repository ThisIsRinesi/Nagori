use anyhow::Result;
use clap::Parser;
use nagori::{
    cli::{self, Cli, Commands, DataExportFormatArg},
    config::Config,
    export::{self, DataExportOptions},
    native_host,
    steam::SteamResolver,
    storage::{Storage, StorageOpenMode},
};
use std::fs;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    if let Commands::Narration { action } = &cli.command {
        let path = cli
            .config
            .clone()
            .unwrap_or_else(nagori::config::existing_config_path);
        let response = nagori::narration::execute(action, &path);
        let ok = response["ok"] == true;
        cli::print_json(&response)?;
        if !ok {
            std::process::exit(1)
        }
        return Ok(());
    }
    if let Commands::Discovery(command) = &cli.command {
        let response = nagori::discovery_cli::execute(command);
        let failed = matches!(response, nagori::discovery_cli::Response::Error { .. });
        if let nagori::discovery_cli::Response::Error { error, .. } = &response
            && !cli.json
        {
            eprintln!("{}: {}", error.code, error.message);
        }
        cli::print_json(&response)?;
        if failed {
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Commands::Settings { action } = &cli.command {
        let path = cli
            .config
            .clone()
            .unwrap_or_else(nagori::config::existing_config_path);
        let result = match action {
            cli::SettingsAction::Read => nagori::settings::read(&path),
            cli::SettingsAction::Visibility => {
                nagori::settings::visibility(&path, cli.database.as_deref())
            }
            cli::SettingsAction::Update => nagori::settings::update_stdin(&path),
        };
        match result {
            Ok(value) => cli::print_json(&value)?,
            Err(error) => {
                cli::print_json(&serde_json::json!({"ok": false, "error": error.to_string()}))?;
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    if let Commands::Explore { command } = &cli.command {
        let response =
            nagori::explore::execute(command, cli.config.as_deref(), cli.database.as_deref());
        let failed = response.is_err();
        cli::print_json(&response)?;
        if failed {
            std::process::exit(1);
        }
        return Ok(());
    }
    if let Commands::Memories { through, options } = &cli.command {
        let path = cli
            .config
            .unwrap_or_else(nagori::config::existing_config_path);
        let config = Config::load(Some(&path))?;
        let storage = Storage::open_read_only(cli.database.as_deref(), &config)?;
        return cli::print_json(&nagori::flow::memories::report_with_options(
            &storage, &config, *through, *options,
        )?);
    }
    if let Commands::Flow {
        from,
        through,
        options,
    } = &cli.command
    {
        let path = cli
            .config
            .unwrap_or_else(nagori::config::existing_config_path);
        let config = Config::load(Some(&path))?;
        let storage = Storage::open_read_only(cli.database.as_deref(), &config)?;
        return cli::print_json(&nagori::flow::report_with_options(
            &storage, &config, *from, *through, *options,
        )?);
    }
    let config = Config::load(cli.config.as_deref())?;

    if let Commands::Doctor = &cli.command {
        cli::doctor(&config, cli.database.as_deref()).await?;
        return Ok(());
    }
    if let Commands::NativeHost = &cli.command {
        native_host::run(cli.database.as_deref(), cli.config.as_deref())?;
        return Ok(());
    }
    config.log_warnings();

    if let Commands::Purge {
        dry_run: false,
        confirm: false,
        ..
    } = &cli.command
    {
        anyhow::bail!("purge is destructive; rerun with --confirm or use --dry-run");
    }
    let storage_mode = match &cli.command {
        Commands::RepairTitles { .. } | Commands::Purge { dry_run: false, .. } => {
            StorageOpenMode::ReadWriteMigrate
        }
        _ => StorageOpenMode::ReadOnly,
    };
    let mut storage = if matches!(&cli.command, Commands::Purge { dry_run: false, .. }) {
        Storage::open_exclusive(cli.database.as_deref(), &config)?
    } else {
        Storage::open_with_mode(cli.database.as_deref(), &config, storage_mode)?
    };
    let mut steam = SteamResolver::default();

    match cli.command {
        Commands::Narration { .. } => unreachable!("narration dispatched before storage"),
        Commands::Discovery(_) => unreachable!("discovery dispatched before activity storage"),
        Commands::Flow { .. } | Commands::Memories { .. } | Commands::Explore { .. } => {
            unreachable!("exploration dispatched before ordinary reports")
        }
        Commands::TrackingStatus => {
            cli::print_json(&storage.tracking_status(&config, nagori::clock::unix_now())?)?;
        }
        Commands::Today => {
            cli::print_report(
                "Today",
                steam.resolve_totals(storage.totals_for_today()?),
                &config,
                cli.json,
            )?;
        }
        Commands::Week => {
            cli::print_report(
                "This Week",
                steam.resolve_totals(storage.totals_for_week()?),
                &config,
                cli.json,
            )?;
        }
        Commands::Apps => {
            cli::print_report(
                "All Time",
                steam.resolve_totals(storage.totals_all_time()?),
                &config,
                cli.json,
            )?;
        }
        Commands::Range { from, to } => {
            let rows = storage.totals_for_date_range(&from, &to)?;
            cli::print_report(
                &format!("{from} through {to}"),
                steam.resolve_totals(rows),
                &config,
                cli.json,
            )?;
        }
        Commands::Summary { lens, offset, days } => {
            let report =
                cli::summary_report(&storage, &mut steam, &config, lens.into(), offset, days)?;
            cli::print_summary(&report)?;
        }
        Commands::ActivityDetail {
            lens,
            offset,
            app,
            domain,
        } => {
            let (kind, key) = if let Some(app) = app {
                ("app", app)
            } else {
                ("domain", domain.unwrap())
            };
            cli::print_json(&nagori::report::activity_detail(
                &storage,
                &mut steam,
                &config,
                lens.into(),
                offset,
                kind,
                &key,
            )?)?;
        }
        Commands::Insights { lens, offset } => {
            let report = cli::insights_report(&storage, &mut steam, &config, lens.into(), offset)?;
            cli::print_insights(&report, cli.json)?;
        }
        Commands::ExportData {
            lens,
            offset,
            format,
            scope,
            output,
        } => {
            let data = export::build_data_export(
                &storage,
                &mut steam,
                &config,
                DataExportOptions {
                    lens: lens.into(),
                    offset,
                    scope: scope.into(),
                },
            )?;
            match format {
                DataExportFormatArg::Json => {
                    if let Some(parent) = output.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(&output, serde_json::to_string_pretty(&data)?)?;
                    println!("Exported {}", output.display());
                }
                DataExportFormatArg::Csv => {
                    export::write_data_export_csv(&data, &output)?;
                    println!("Exported CSV bundle {}", output.display());
                }
            }
        }
        Commands::Purge {
            before,
            older_than_days,
            all,
            dry_run,
            vacuum,
            confirm,
        } => {
            if !dry_run && !confirm {
                anyhow::bail!("purge is destructive; rerun with --confirm or use --dry-run");
            }
            let cutoff = cli::purge_cutoff(before.as_deref(), older_than_days, all)?;
            let report = storage.purge_before(cutoff, dry_run, vacuum)?;
            cli::print_purge_report(&report, cli.json)?;
        }
        Commands::Goals { lens, offset } => {
            let report = cli::goal_report(&storage, &mut steam, &config, lens.into(), offset)?;
            cli::print_goal_report(&report, cli.json)?;
        }
        Commands::Digest { lens, offset } => {
            let report = cli::digest_report(&storage, &mut steam, &config, lens.into(), offset)?;
            cli::print_digest(&report, cli.json)?;
        }
        Commands::WidgetInsight { lens, offset } => {
            let insight =
                cli::widget_insight_report(&storage, &mut steam, &config, lens.into(), offset)?;
            cli::print_widget_insight(insight, cli.json)?;
        }
        Commands::WidgetSummary { lens, offset } => {
            let summary =
                cli::widget_summary_report(&storage, &mut steam, &config, lens.into(), offset)?;
            cli::print_widget_summary(&summary)?;
        }
        Commands::RepairTitles { dry_run } => {
            let repair = storage.repair_titles(&mut steam, &config, dry_run)?;
            cli::print_title_repair(&repair, cli.json)?;
        }
        Commands::Settings { .. } => unreachable!("settings handled before storage opens"),
        Commands::Doctor => unreachable!("doctor is handled before storage opens"),
        Commands::NativeHost => unreachable!("native-host is handled before storage opens"),
    }

    Ok(())
}
