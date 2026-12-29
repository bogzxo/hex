use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "What it is for, in one line")]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Greets somebody by name
    Greet {
        name: String,
        /// In capital letters
        #[arg(long)]
        loud: bool,
    },
}

fn main() {
    println!("{}", run(Arguments::parse().command));
}

fn run(command: Command) -> String {
    match command {
        Command::Greet { name, loud } => {
            let text = format!("Hello, {name}!");
            if loud { text.to_uppercase() } else { text }
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_arguments_are_valid() {
        Arguments::command().debug_assert();
    }

    #[test]
    fn greets_by_name() {
        let given = Arguments::try_parse_from(["{{kebab}}", "greet", "Ada", "--loud"]).unwrap();
        assert_eq!(run(given.command), "HELLO, ADA!");
    }
}
