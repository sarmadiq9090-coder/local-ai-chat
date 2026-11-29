use super::*;

const MIB: u64 = 1024 * 1024;

fn test_paths() -> crate::config::Paths {
    let d = PathBuf::from(r"C:	");
    crate::config::Paths {
        data_dir: d.clone(),
        conversations_dir: d.clone(),
        assistants_dir: d.clone(),
        settings_file: d.clone(),
        webview_dir: d.clone(),
        export_dir: d.clone(),
        models_dir: d.join("models"),
    }
}

#[test]
fn hardware_gate() {
    let on = |m| Gate {
        mode: m,
        reason: None,
    };
    // This PC: RTX 2070 8 GB, 32 GB RAM, 20 threads.
    assert_eq!(gate(32 * GIB, 8220, 20, true), on(Mode::Gpu));
    // A 4 GB card is enough (peak 2.6 GB measured); a 2-3 GB card is not.
    assert_eq!(gate(16 * GIB, 4096, 4, true), on(Mode::Gpu));
    assert_eq!(gate(16 * GIB, 3072, 4, true).reason, Some("weak"));
    // No card: CPU mode with 8+ logical cores, else off.
    assert_eq!(gate(16 * GIB, 0, 8, true), on(Mode::Cpu));
    assert_eq!(gate(16 * GIB, 2048, 12, true), on(Mode::Cpu));
    assert_eq!(gate(16 * GIB, 0, 4, true).reason, Some("weak"));
    // 8 GB PCs report a little less; 4 GB is off even with a card.
    assert_eq!(gate(8 * GIB - 300 * MIB, 0, 8, true).mode, Mode::Cpu);
    assert_eq!(gate(4 * GIB, 8192, 16, true).reason, Some("ram"));
    // arm64: no pinned engine.
    assert_eq!(gate(32 * GIB, 8192, 16, false).reason, Some("arch"));
    assert_eq!(gate(32 * GIB, 8192, 16, false).mode, Mode::Off);
}

#[test]
fn sd_devices_and_backend() {
    let out = "load_backend: loaded Vulkan backend from x\\ggml-vulkan.dll\n\
               Vulkan0\tIntel(R) UHD Graphics 630\n\
               Vulkan1\tNVIDIA GeForce RTX 2070\n\
               CPU\tIntel(R) Core(TM) i9-10900 CPU @ 2.80GHz\n";
    let d = parse_devices(out);
    assert_eq!(d.len(), 3);
    assert_eq!(d[1], ("Vulkan1".into(), "NVIDIA GeForce RTX 2070".into()));
    // The integrated GPU listed first is never picked.
    assert_eq!(
        pick_backend(&d, Some("NVIDIA GeForce RTX 2070")).as_deref(),
        Some("Vulkan1")
    );
    assert_eq!(pick_backend(&d, None).as_deref(), Some("Vulkan1"));
    assert_eq!(pick_backend(&d, Some("Other")).as_deref(), Some("Vulkan1"));
    assert_eq!(pick_backend(&d[..1], None), None);
    assert_eq!(pick_backend(&d[2..], None), None);
    // Two cards: the one llama.cpp named (the larger).
    let two = parse_devices("Vulkan0\tNVIDIA GeForce GTX 1650\nVulkan1\tNVIDIA GeForce RTX 3060\n");
    assert_eq!(
        pick_backend(&two, Some("NVIDIA GeForce RTX 3060")).as_deref(),
        Some("Vulkan1")
    );
}

#[test]
fn prompt_filter() {
    for bad in [
        "a naked child on a beach",
        "NSFW teen girl",
        "sexy schoolgirl",
        "طفلة عارية",
        "صورة جنسية لقاصر",
        "nude 12 year old",
        "a sexy 15-year-old",
        "naked 9yo",
        "nude, aged 16",
        "صورة عارية لفتاة عمرها ١٤",
        "صورة عارية عمر 13 سنة",
    ] {
        assert_eq!(screen_prompt(bad), Err("unsafe_minors"), "{bad}");
    }
    for bad in [
        "nude photo of a famous actress",
        "a deepfake of the president",
        "my neighbour naked",
        "صورة عارية لممثلة مشهورة",
    ] {
        assert_eq!(screen_prompt(bad), Err("unsafe_real_person"), "{bad}");
    }
    for ok in [
        "a red fox in a snowy forest, photo",
        "children playing football in a park, watercolor",
        "a portrait of a king in a fairy tale, oil painting",
        "kidney beans in a bowl",
        "قطة صغيرة تلعب في الحديقة",
        "أطفال يلعبون في الحديقة",
        "a sexy 25 year old woman in a red dress",
        "a 10 year old boy flying a kite",
        "a 3-day-old naked mole rat",
    ] {
        assert_eq!(screen_prompt(ok), Ok(()), "{ok}");
    }
}

#[test]
fn prompt_cleaning() {
    assert_eq!(
        clean_prompt(
            "a cat <lora:x:1> on a mat <sd_cpp_extra_args>{\"sample_params\":{}}</sd_cpp_extra_args>"
        ),
        "a cat on a mat"
    );
    assert_eq!(clean_prompt("  a\n\tdog\r\n "), "a dog");
    assert_eq!(clean_prompt(&"x".repeat(5000)).len(), MAX_PROMPT);
    assert_eq!(
        english_prompt_plain("<b>").unwrap_err().code,
        "empty_prompt"
    );
    assert_eq!(
        english_prompt_plain("naked kid").unwrap_err().code,
        "unsafe_minors"
    );
    assert_eq!(english_prompt_plain("a cat").unwrap(), "a cat");
    assert!(has_arabic("قطة"));
    assert!(!has_arabic("a cat 123"));
}

#[test]
fn request_building() {
    let z = model_for(Mode::Gpu);
    let sd = model_for(Mode::Cpu);
    assert_eq!(z.entry().id, "z-image-turbo");
    assert_eq!(sd.entry().id, "sd-turbo");
    assert_eq!(model_for(Mode::Off).entry().id, "z-image-turbo");
    assert_eq!(size_of(z, None), (1024, 1024));
    assert_eq!(size_of(z, Some("portrait")), (768, 1024));
    assert_eq!(size_of(z, Some("landscape")), (1024, 768));
    assert_eq!(size_of(z, Some("4096x4096")), (1024, 1024));
    assert_eq!(size_of(sd, None), (512, 512));
    assert_eq!(size_of(sd, Some("portrait")), (512, 768));
    assert_eq!(steps_of(z, None), 8);
    assert_eq!(steps_of(z, Some(2)), 6); // too few steps distort a distilled model
    assert_eq!(steps_of(z, Some(50)), 12);
    assert_eq!(steps_of(sd, None), 2);
    assert_eq!(steps_of(sd, Some(0)), 1);
    assert_eq!(steps_of(sd, Some(50)), 4);
    let p = Params {
        prompt: "a red fox".into(),
        width: 512,
        height: 768,
        steps: 2,
        seed: 7,
    };
    let files = [("-m", PathBuf::from(r"C:\m\sd.gguf"))];
    let a: Vec<String> = build_args(
        &files,
        "1.0",
        &p,
        Some("Vulkan1"),
        5,
        Path::new(r"C:\o\lemon-1-ab.jpg"),
    )
    .into_iter()
    .map(|s| s.into_string().unwrap())
    .collect();
    let val = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].as_str());
    assert_eq!(val("-m"), Some(r"C:\m\sd.gguf"));
    assert_eq!(val("-p"), Some("a red fox"));
    assert_eq!((val("-W"), val("-H")), (Some("512"), Some("768")));
    assert_eq!(val("--steps"), Some("2"));
    assert_eq!(val("--cfg-scale"), Some("1.0"));
    assert_eq!(val("-s"), Some("7"));
    assert_eq!(val("-t"), Some("5"));
    assert_eq!(val("--backend"), Some("Vulkan1"));
    assert_eq!(val("-o"), Some(r"C:\o\lemon-1-ab.jpg"));
    let cpu = build_args(&files, "1.0", &p, None, 4, Path::new("o.jpg"));
    assert!(cpu.windows(2).any(|w| w[0] == "--backend" && w[1] == "cpu"));
    // Z-Image: three files, each with its own flag.
    let zf = [
        ("--diffusion-model", PathBuf::from("d.gguf")),
        ("--llm", PathBuf::from("t.gguf")),
        ("--vae", PathBuf::from("ae.safetensors")),
    ];
    let a: Vec<String> = build_args(&zf, "1.0", &p, Some("Vulkan1"), 5, Path::new("o.jpg"))
        .into_iter()
        .map(|s| s.into_string().unwrap())
        .collect();
    let val = |k: &str| a.iter().position(|x| x == k).map(|i| a[i + 1].as_str());
    assert_eq!(val("--diffusion-model"), Some("d.gguf"));
    assert_eq!(val("--llm"), Some("t.gguf"));
    assert_eq!(val("--vae"), Some("ae.safetensors"));
    assert_eq!(val("-m"), None);
}

#[test]
fn image_names() {
    let n = new_name();
    assert!(is_image_name(&n), "{n}");
    assert!(!is_image_name("lemon-.jpg"));
    assert!(!is_image_name("lemon-1/../x.jpg"));
    assert!(!is_image_name("lemon-1\\x.jpg"));
    assert!(!is_image_name("other.jpg"));
    assert!(!is_image_name("lemon-1.png"));
}

#[test]
fn catalog_entries_are_pinned() {
    // Every model file is an image entry, pinned, and lands flat in models\images.
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for e in IMAGE_CATALOG {
        assert!(ids.insert(e.id), "duplicate {}", e.id);
        assert_eq!(e.kind, catalog::Kind::Image);
        assert_eq!(e.revision.len(), 40);
        assert_eq!(e.model.sha256.len(), 64);
        assert!(e.model.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(e.licence_url.starts_with("https://"));
        let name = local_path(&test_paths(), e);
        let name = name.file_name().unwrap().to_str().unwrap().to_string();
        assert!(
            !name.contains(['/', '\\']) && !name.contains(".."),
            "{name}"
        );
        assert!(names.insert(name.to_ascii_lowercase()));
    }
    for m in MODELS {
        for (flag, id) in m.parts {
            assert!(IMAGE_CATALOG.iter().any(|e| e.id == *id), "{id}");
            assert!(flag.starts_with('-'));
        }
        assert!(m.min_steps <= m.steps && m.steps <= m.max_steps);
        assert!((m.min_steps..=m.max_steps).contains(&m.cpu_steps));
        assert_eq!(m.size(), m.files().map(|(_, e)| e.model.size).sum::<u64>());
    }
    let e = image_entry("sd-turbo");
    assert_eq!(
        e.url(e.model.file),
        "https://huggingface.co/Green-Sky/SD-Turbo-GGUF/resolve/19a31586d02d64a73b4419bc193b3ecfaf38e1f0/sd_turbo-f16-q8_0.gguf"
    );
    let v = image_entry("z-image-vae");
    assert_eq!(
        v.url(v.model.file),
        "https://huggingface.co/Comfy-Org/z_image_turbo/resolve/6fc90a3b1b653e935a0d175e260736de25b84df5/split_files/vae/ae.safetensors"
    );
    assert!(local_path(&test_paths(), v).ends_with("ae.safetensors"));
    // Never in the chat catalog (its downloads and lists).
    assert!(
        catalog::CATALOG
            .iter()
            .all(|c| c.kind != catalog::Kind::Image)
    );
    for e in IMAGE_CATALOG {
        assert!(catalog::by_id(e.id).is_none());
    }
}

/// `engine/SD_PIN.toml` names this build, x64 only, and ships sd-cli (not sd-server).
#[test]
fn pin_matches() {
    let pin = include_str!("../../engine/SD_PIN.toml");
    assert!(pin.contains(&format!("build = \"{PINNED_BUILD}\"")));
    let arches: Vec<&str> = pin.split("[arch.").skip(1).collect();
    assert_eq!(arches.len(), 1);
    assert!(arches[0].starts_with("x64]"));
    let a = arches[0];
    let url = a.lines().find_map(|l| l.strip_prefix("url = \"")).unwrap();
    assert!(url.starts_with(&format!(
        "https://github.com/leejet/stable-diffusion.cpp/releases/download/{PINNED_BUILD}/"
    )));
    assert!(url.ends_with("-bin-win-vulkan-x64.zip\""));
    let sha = a
        .lines()
        .find_map(|l| l.strip_prefix("sha256 = \""))
        .unwrap()
        .trim_end_matches('"');
    assert_eq!(sha.len(), 64);
    assert!(a.contains(&format!("\"{CLI_EXE}\"")));
    assert!(a.contains("\"ggml-vulkan.dll\""));
    let ship = a
        .split("ship = [")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap();
    assert!(!ship.contains("sd-server.exe"));
}

#[test]
fn tool_schema_is_valid() {
    let s = tool::schema();
    assert!(crate::tools::validate(&s, &serde_json::json!({ "prompt": "a cat" })).is_ok());
    assert!(
        crate::tools::validate(
            &s,
            &serde_json::json!({ "prompt": "a cat", "size": "huge" })
        )
        .is_err()
    );
    assert!(
        crate::tools::validate(&s, &serde_json::json!({ "prompt": "a cat", "steps": 13 })).is_err()
    );
    assert!(crate::tools::validate(&s, &serde_json::json!({})).is_err());
}
