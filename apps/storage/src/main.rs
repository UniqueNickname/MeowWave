use std::{env, error::Error, path::Path};

use meowwave_storage::{Kind, Storage};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [command, root, budget, reserve, rest @ ..] = args.as_slice() else {
        return Err("Usage: meowwave-storage check ROOT BUDGET_BYTES RESERVE_BYTES | stage ROOT BUDGET_BYTES RESERVE_BYTES KIND FILE SHA256".into());
    };
    if !matches!((command.as_str(), rest.len()), ("check", 0) | ("stage", 3)) {
        return Err("invalid storage command".into());
    }
    let mut storage = Storage::open(Path::new(root), budget.parse()?, reserve.parse()?).await?;
    if let [kind, source, digest] = rest {
        let kind = match kind.as_str() {
            "audio" => Kind::Audio,
            "artwork" => Kind::Artwork,
            _ => return Err("invalid object kind".into()),
        };
        storage.stage(kind, Path::new(source), digest).await?;
    }
    println!(
        "Storage node {}: local inventory checked",
        storage.node_id()
    );
    storage.close().await;
    Ok(())
}
