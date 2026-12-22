use github_personal_stats_core::custom_languages::{
    CUSTOM_LANGUAGES, custom_language_by_extension,
};
use std::hash::{DefaultHasher, Hash, Hasher};

const LANGUAGES: &[(&str, &str)] = &[
    ("3ds", "3D Models"),
    ("avif", "Images"),
    ("astro", "Astro"),
    ("bash", "Shell"),
    ("bat", "Batchfile"),
    ("blend", "3D Models"),
    ("bmp", "Images"),
    ("c", "C"),
    ("cc", "C++"),
    ("cjs", "JavaScript"),
    ("clj", "Clojure"),
    ("cljc", "Clojure"),
    ("cljs", "Clojure"),
    ("cpp", "C++"),
    ("cs", "C#"),
    ("css", "CSS"),
    ("csv", "CSV"),
    ("dart", "Dart"),
    ("dae", "3D Models"),
    ("edn", "Clojure"),
    ("el", "Emacs Lisp"),
    ("elm", "Elm"),
    ("erl", "Erlang"),
    ("ex", "Elixir"),
    ("exs", "Elixir"),
    ("fish", "Shell"),
    ("fbx", "3D Models"),
    ("gif", "Images"),
    ("glb", "3D Models"),
    ("gltf", "3D Models"),
    ("go", "Go"),
    ("gradle", "Gradle"),
    ("graphql", "GraphQL"),
    ("h", "C"),
    ("hpp", "C++"),
    ("hs", "Haskell"),
    ("html", "HTML"),
    ("heic", "Images"),
    ("heif", "Images"),
    ("ico", "Images"),
    ("ipynb", "Jupyter Notebook"),
    ("java", "Java"),
    ("jl", "Julia"),
    ("jpeg", "Images"),
    ("jpg", "Images"),
    ("js", "JavaScript"),
    ("json", "JSON"),
    ("jsx", "JavaScript"),
    ("kt", "Kotlin"),
    ("kts", "Kotlin"),
    ("lua", "Lua"),
    ("md", "Markdown"),
    ("mjs", "JavaScript"),
    ("mk", "Makefile"),
    ("ml", "OCaml"),
    ("mli", "OCaml"),
    ("mm", "Objective-C"),
    ("mod", "Go"),
    ("mtl", "3D Models"),
    ("nim", "Nim"),
    ("nix", "Nix"),
    ("obj", "3D Models"),
    ("php", "PHP"),
    ("pl", "Perl"),
    ("ply", "3D Models"),
    ("pm", "Perl"),
    ("png", "Images"),
    ("proto", "Protocol Buffers"),
    ("psd", "Images"),
    ("ps1", "PowerShell"),
    ("py", "Python"),
    ("r", "R"),
    ("rb", "Ruby"),
    ("rs", "Rust"),
    ("scala", "Scala"),
    ("scss", "SCSS"),
    ("sh", "Shell"),
    ("sql", "SQL"),
    ("step", "3D Models"),
    ("stl", "3D Models"),
    ("stp", "3D Models"),
    ("sum", "Go"),
    ("svelte", "Svelte"),
    ("svg", "Images"),
    ("swift", "Swift"),
    ("tf", "Terraform"),
    ("tif", "Images"),
    ("tiff", "Images"),
    ("toml", "TOML"),
    ("ts", "TypeScript"),
    ("tsx", "TypeScript"),
    ("txt", "Text"),
    ("usd", "3D Models"),
    ("usda", "3D Models"),
    ("usdc", "3D Models"),
    ("usdz", "3D Models"),
    ("vim", "Vim Script"),
    ("vue", "Vue"),
    ("vrm", "3D Models"),
    ("webp", "Images"),
    ("xml", "XML"),
    ("yaml", "YAML"),
    ("yml", "YAML"),
    ("zig", "Zig"),
    ("zsh", "Shell"),
];

pub const OTHER: &str = "Other";

const GENERATED_DIRECTORIES: &[&str] = &[
    ".git",
    ".cache",
    ".system_generated",
    "__pycache__",
    "node_modules",
    "target",
    "dist",
    "vendor",
];

const NON_SOURCE_LANGUAGES: &[&str] = &["Other", "JSON", "CSV", "Text", "Images", "3D Models"];

pub(crate) fn fingerprint() -> u64 {
    let mut hasher = DefaultHasher::new();
    LANGUAGES.hash(&mut hasher);
    GENERATED_DIRECTORIES.hash(&mut hasher);
    NON_SOURCE_LANGUAGES.hash(&mut hasher);
    "decoded-tool-paths".hash(&mut hasher);
    for language in CUSTOM_LANGUAGES {
        language.name.hash(&mut hasher);
        language.extensions.hash(&mut hasher);
    }
    hasher.finish()
}

pub fn from_extension(extension: &str) -> &'static str {
    if let Some(language) = custom_language_by_extension(extension) {
        return language.name;
    }
    let trimmed = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|(candidate, _)| *candidate == trimmed)
        .map(|(_, language)| *language)
        .unwrap_or(OTHER)
}

pub(crate) fn source_path(path: &str, fallback_extension: &str) -> Option<&'static str> {
    let parts: Vec<_> = path.split(['/', '\\']).collect();
    if parts
        .iter()
        .any(|part| GENERATED_DIRECTORIES.contains(part))
        || parts.windows(2).any(|pair| {
            matches!(
                pair,
                [
                    ".codex",
                    "sessions" | "archived_sessions" | "visualizations"
                ] | [".claude", "projects"]
                    | [".pi", "sessions"]
            )
        })
    {
        return None;
    }
    let file = parts.last().copied().unwrap_or_default();
    let name = match file {
        "Makefile" | "makefile" | "GNUmakefile" => "Makefile",
        "Dockerfile" | "Containerfile" => "Dockerfile",
        _ => from_extension(
            file.rsplit_once('.')
                .map_or(fallback_extension, |(_, ext)| ext),
        ),
    };
    (!NON_SOURCE_LANGUAGES.contains(&name)).then_some(name)
}
