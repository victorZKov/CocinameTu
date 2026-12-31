#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::todo)
)]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use seed_builder::build_seed_sqlite;

struct CliArgs {
    output: PathBuf,
    foods_csv: Option<PathBuf>,
    subs_csv: Option<PathBuf>,
    overwrite: bool,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut output = PathBuf::from("assets/nutrition_seed.sqlite");
    let mut foods_csv = None;
    let mut subs_csv = None;
    let mut overwrite = true;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--output" | "-o" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta la ruta tras --output".to_string())?;
                output = PathBuf::from(val);
            }
            "--import-foods-csv" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta la ruta tras --import-foods-csv".to_string())?;
                foods_csv = Some(PathBuf::from(val));
            }
            "--import-subs-csv" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta la ruta tras --import-subs-csv".to_string())?;
                subs_csv = Some(PathBuf::from(val));
            }
            "--append" => {
                overwrite = false;
            }
            "--help" | "-h" => {
                return Err(
                    "Uso: seed-builder [--output <ruta.sqlite>] [--import-foods-csv <bedca.csv>] [--import-subs-csv <subs.csv>] [--append]"
                        .to_string(),
                );
            }
            other => {
                return Err(format!("argumento no reconocido: {other}"));
            }
        }
    }

    Ok(CliArgs {
        output,
        foods_csv,
        subs_csv,
        overwrite,
    })
}

fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    match build_seed_sqlite(
        &cli.output,
        cli.foods_csv.as_deref(),
        cli.subs_csv.as_deref(),
        cli.overwrite,
    ) {
        Ok(report) => {
            println!(
                "Semilla generada en '{}': {} alimentos y {} sustituciones verificadas.",
                cli.output.display(),
                report.total_foods_in_db,
                report.total_substitutions_in_db
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Error generando semilla nutricional: {err}");
            ExitCode::from(1)
        }
    }
}
