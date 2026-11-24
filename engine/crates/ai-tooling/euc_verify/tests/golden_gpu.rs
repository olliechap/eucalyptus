//! A golden compare on a small GPU render: a lit box, captured at a fixed time, proposed by an
//! agent, approved by a person once the task is done, then compared with fresh renders. Returns
//! early when the machine has no GPU adapter (lavapipe counts as one).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{DeferredFeature, InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_verify::golden::{gpu_class, NoTasksDone};
use euc_verify::{
    Artefact, Comparator, FsGoldenStore, GoldenKey, GoldenStore, Image, Principal, TaskBoard,
    VerifyError, VerifySettings,
};

const SIZE: u32 = 64;

#[derive(Clone, Default)]
struct Board(Arc<Mutex<BTreeMap<String, String>>>);

impl TaskBoard for Board {
    fn done_by(&self, task: &str) -> Option<String> {
        self.0.lock().ok()?.get(task).cloned()
    }
}

/// A box lit from `light`, seen from the front right, as an image. `None` without an adapter.
fn render_box(light: Vec3) -> Option<(Image, String)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).ok()?;
    let mut lit = DeferredFeature::new();
    lit.light.direction = light;
    r.remove_feature(DeferredFeature::NAME);
    r.add_feature(Box::new(lit)).ok()?;
    {
        let device = r.device().clone();
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .ok()?;
        let geometry = scene.meshes_mut().single(mesh).ok()?;
        scene
            .spawn(InstanceDesc::new(geometry, WorldPos::ORIGIN))
            .ok()?;
    }
    let eye = WorldPos(DVec3::new(1.6, 0.8, 1.6));
    let view = View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(WorldPos::ORIGIN);
    let rgba = r
        .render_and_capture_at(&[view], ViewId(0), 1.25)
        .ok()?
        .to_rgba8()?;
    let class = gpu_class(&r.device().info().name);
    Some((Image::new(SIZE, SIZE, rgba).ok()?, class))
}

#[test]
fn a_rendered_golden_is_approved_by_a_person_and_catches_a_lighting_change() {
    let Some((first, class)) = render_box(Vec3::new(-1.0, -0.5, -0.3)) else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let root: PathBuf =
        std::env::temp_dir().join(format!("euc_verify_golden_gpu_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let board = Board::default();
    let store = FsGoldenStore::at(
        &root.join("goldens"),
        &root.join("proposals"),
        board.clone(),
    );
    let key = GoldenKey::new(
        "fixtures.box",
        "high.front",
        "headless",
        Some(&class),
        "debug",
    );
    let agent = Principal::Agent("render-agent".into());

    let proposal = store
        .propose(&key, &Artefact::Image(first.clone()), &agent, "T-7")
        .unwrap();
    board
        .0
        .lock()
        .unwrap()
        .insert("T-7".into(), "olivia".into());
    assert!(matches!(
        store.approve(&proposal, &agent),
        Err(VerifyError::AgentApproval(_))
    ));
    assert!(store.get(&key).unwrap().is_none());
    store
        .approve(&proposal, &Principal::Human("olivia".into()))
        .unwrap();

    let comparator = Comparator::image(&VerifySettings::default(), Vec::new());
    let (again, _) = render_box(Vec3::new(-1.0, -0.5, -0.3)).unwrap();
    let same = store
        .compare(&key, &Artefact::Image(again), &comparator)
        .unwrap();
    assert!(same.passed, "{}", same.detail);

    let (moved, _) = render_box(Vec3::new(1.0, -0.5, 0.3)).unwrap();
    let moved = Artefact::Image(moved);
    let changed = store.compare(&key, &moved, &comparator).unwrap();
    assert!(
        !changed.passed,
        "a light from the other side must fail: {}",
        changed.detail
    );
    let written = changed.save_images(&root.join("evidence"), &moved).unwrap();
    assert_eq!(written.len(), 3, "actual, golden and heatmap");

    let other_gpu = GoldenKey::new(
        "fixtures.box",
        "high.front",
        "headless",
        Some("other-gpu"),
        "debug",
    );
    let missing = store.compare(&other_gpu, &moved, &comparator).unwrap();
    assert!(!missing.passed && missing.golden.is_none());

    let none_done = FsGoldenStore::at(&root.join("goldens"), &root.join("proposals"), NoTasksDone);
    let late = none_done.propose(&key, &moved, &agent, "T-8").unwrap();
    assert!(none_done
        .approve(&late, &Principal::Human("olivia".into()))
        .is_err());
    std::fs::remove_dir_all(&root).unwrap();
}
