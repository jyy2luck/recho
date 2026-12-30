use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

const USAGE: &str =
    "Usage: recho --run-collection PLAN.json [--env FILE.json] [--report FILE.json]";

#[derive(Debug, PartialEq)]
struct Plan {
    path: PathBuf,
    environment: Option<PathBuf>,
    report: Option<PathBuf>,
}

fn parse(arguments: impl Iterator<Item = OsString>) -> Result<Option<Plan>, &'static str> {
    let mut arguments = arguments.peekable();
    if arguments.peek().is_some_and(|first| first == "--help") {
        arguments.next();
        return if arguments.next().is_none() {
            Ok(None)
        } else {
            Err("--help does not accept additional arguments")
        };
    }
    let path = |value: &OsStr| !value.is_empty() && !value.as_encoded_bytes().starts_with(b"--");
    let mut plan = Plan {
        path: arguments
            .next()
            .filter(|value| path(value))
            .map(PathBuf::from)
            .ok_or("A collection run plan file is required")?,
        environment: None,
        report: None,
    };
    while let Some(option) = arguments.next() {
        let (destination, error) = match option.to_str() {
            Some("--env") => (&mut plan.environment, "Specify --env once with a file path"),
            Some("--report") => (&mut plan.report, "Specify --report once with a file path"),
            _ => return Err("Unknown collection runner option"),
        };
        if destination.is_some() {
            return Err(error);
        }
        *destination = Some(PathBuf::from(
            arguments.next().filter(|value| path(value)).ok_or(error)?,
        ));
    }
    Ok(Some(plan))
}

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> i32 {
    let plan = match parse(arguments) {
        Ok(Some(plan)) => plan,
        Ok(None) => {
            println!("{USAGE}");
            return 0;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return 2;
        }
    };
    let result = tokio::runtime::Runtime::new()
        .map_err(|error| error.to_string())
        .and_then(|runtime| {
            runtime.block_on(recho_desktop::run_collection_ci(
                &plan.path,
                plan.environment.as_deref(),
                plan.report.as_deref(),
            ))
        });
    match result {
        Ok(passed) => i32::from(!passed),
        Err(error) => {
            eprintln!("{error}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> impl Iterator<Item = OsString> {
        values.iter().map(OsString::from)
    }

    #[test]
    fn runner_cli_reads_plan_and_named_paths() {
        assert_eq!(
            parse(args(&[
                "运行计划.json",
                "--report",
                "reports/my report.json",
                "--env",
                "env.json"
            ])),
            Ok(Some(Plan {
                path: "运行计划.json".into(),
                environment: Some("env.json".into()),
                report: Some("reports/my report.json".into()),
            }))
        );
        assert_eq!(parse(args(&["--help"])), Ok(None));
    }

    #[test]
    fn runner_cli_rejects_ambiguous_or_incomplete_arguments() {
        for values in [
            &[][..],
            &["--help", "plan.json"][..],
            &["--env", "env.json"][..],
            &["plan.json", "--report"][..],
            &["plan.json", "--env", "--report", "report.json"][..],
            &["plan.json", "--env", "first.json", "--env", "second.json"][..],
            &["plan.json", "--unknown", "value"][..],
        ] {
            assert!(parse(args(values)).is_err(), "{values:?}");
        }
    }
}
