//! `UIBatchPlannerTest` — draws change places to share a draw call, and never two that overlap.
//!
//! The planner is a function of `rendering::batch` that nobody else can call. It is asked here through what uses
//! it, a [`DrawBatcher`], and the order is read back from the buffers: each draw writes its own number into the
//! colour of its vertices. So what is tested is the order in which the device would get them.
//!
//! What cannot be seen from there is on which layer a draw was put. Java asserts that it is the lowest it can
//! have. That would catch a planner that is right and merges less than it could, of which the counts below catch
//! the shapes a UI has.
//!
//! Not repeated: `sandwichKeepsThreeBatches` and `layerBoundaryMergesMatchingKeys`, which are
//! `draws_change_places_only_where_they_do_not_overlap` and `a_layer_starts_with_the_key_the_last_one_ended_on`.
//! `addingPastTheInitialCapacityKeepsEarlierCommands` is about an array that grows, and this one is a `Vec`; the
//! scenes here are as large.

use glam::Vec2;
use ldlib2::gui::ui::rendering::batch::{
    DrawBatcher, DrawList, Material, Mesh, Quad, VertexFormat,
};
use ldlib2::math::{Rect, Size};
use ldlib2::utils::Rng;

const VIEW: Size = Size::of(3840, 2160);

/// `Cmd` — a key, and the pixels.
type Command = (usize, Rect);

fn command(key: usize, [left, up, right, down]: [i32; 4]) -> Command {
    (key, Rect::of_absolute(left, up, right, down))
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.left < b.right && b.left < a.right && a.up < b.down && b.up < a.down
}

fn draw(batcher: &mut DrawBatcher, number: usize, (key, area): Command) {
    let corner = |x: i32, y: i32| Vec2::new(x as f32, y as f32);
    let (from, to) = (corner(area.left, area.up), corner(area.right, area.down));
    let mut mesh = Mesh::new(VertexFormat::Plain);
    mesh.quad(Quad::new(from, to - from), &[number as f32]);
    let material = Material::Image(key.to_string());
    assert!(batcher.mesh(material, mesh, Some((from, to)), None));
}

/// The numbers of the draws in each batch, and its key.
fn batches(list: &DrawList) -> Vec<(String, Vec<usize>)> {
    let vertices = list.vertices(VertexFormat::Plain);
    let stride = VertexFormat::Plain.stride();
    let batches = list.batches().map(|batch| {
        let Material::Image(key) = &batch.material else {
            panic!("{:?} was not drawn", batch.material);
        };
        let indices = list.indices[batch.indices.clone()].iter();
        let numbers = indices.map(|index| {
            let vertex = batch.base_vertex + usize::from(*index);
            // The red, after a position and a texture coordinate.
            vertices[vertex * stride + 5] as usize
        });
        let mut numbers: Vec<_> = numbers.collect();
        numbers.dedup();
        (key.clone(), numbers)
    });
    batches.collect()
}

/// `verify`: every draw once, no two swapped that overlap, one key to a batch, and none next to its like.
#[track_caller]
fn verify(batches: &[(String, Vec<usize>)], commands: &[Command]) {
    let mut order: Vec<usize> = Vec::new();
    for (key, numbers) in batches {
        for number in numbers {
            assert_eq!(*key, commands[*number].0.to_string(), "two keys in one");
        }
        order.extend(numbers);
    }
    for pair in batches.windows(2) {
        assert_ne!(pair[0].0, pair[1].0, "neighbours should be one batch");
    }
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..commands.len()).collect::<Vec<_>>());
    for (place, later) in order.iter().enumerate() {
        for earlier in &order[..place] {
            let is_kept = earlier < later || !overlap(commands[*earlier].1, commands[*later].1);
            assert!(is_kept, "{earlier} and {later} changed places");
        }
    }
}

/// `plan` — how many draw calls these become.
#[track_caller]
fn plan(commands: &[Command]) -> usize {
    let mut batcher = DrawBatcher::new(VIEW);
    for (number, command) in commands.iter().enumerate() {
        draw(&mut batcher, number, *command);
    }
    let batches = batches(&batcher.finish());
    verify(&batches, commands);
    batches.len()
}

/// `empty`, `cardsWithTextCollapseToTwoBatches`, `sameKeyOverlapStaysInOneBatch`.
#[test]
fn a_hundred_cards_with_a_text_are_two_draw_calls() {
    assert_eq!(plan(&[]), 0);
    let cards = (0..100).flat_map(|at| {
        let (x, y) = (at % 10 * 50, at / 10 * 30);
        [
            command(0, [x, y, x + 45, y + 25]),
            command(1, [x + 5, y + 5, x + 40, y + 15]),
        ]
    });
    assert_eq!(plan(&cards.collect::<Vec<_>>()), 2);
    let pile = [[0, 0, 10, 10], [5, 5, 15, 15], [2, 2, 8, 8]];
    assert_eq!(plan(&pile.map(|area| command(3, area))), 1);
}

/// `touchingEdgesDoNotOverlap`, to the right and below.
#[test]
fn draws_that_touch_do_not_overlap() {
    let tiles = [
        command(0, [0, 0, 10, 10]),
        command(1, [10, 0, 20, 10]),
        command(0, [20, 0, 30, 10]),
        command(1, [0, 10, 10, 20]),
    ];
    assert_eq!(plan(&tiles), 2);
}

/// `fullScreenBackgroundsAreFences`.
#[test]
fn nothing_gets_past_a_draw_over_the_whole_screen() {
    let screens = [
        command(0, [0, 0, 3840, 2160]),
        command(1, [10, 10, 20, 20]),
        command(0, [0, 0, 3840, 2160]),
        command(1, [30, 30, 40, 40]),
    ];
    assert_eq!(plan(&screens), 4);
}

/// Up to `most` draws, one in ten of them large.
fn scene(rng: &mut Rng, most: usize) -> Vec<Command> {
    let mut below = |bound: i32| rng.next_i32_below(bound);
    let count = 1 + below(most as i32);
    let (keys, extent) = (1 + below(6), 200 + below(1700));
    let screen = Rect::of_absolute(0, 0, VIEW.width, VIEW.height);
    let draws = (0..count).map(|_| {
        let [width, height] = [(); 2].map(|()| {
            let is_large = below(10) == 0;
            1 + below(if is_large { extent } else { extent / 10 })
        });
        let area = Rect::of_relative(below(extent), below(extent), width, height);
        (below(keys) as usize, area.intersects(screen))
    });
    draws.collect()
}

/// `randomScenesKeepOverlapOrder`, where the crate's own test has scenes of up to eighty.
#[test]
fn a_scene_of_hundreds_is_drawn_as_if_nothing_had_moved() {
    let mut rng = Rng::from_seed(34);
    for round in 0..60 {
        let commands = scene(&mut rng, if round % 2 == 0 { 40 } else { 600 });
        plan(&commands);
    }
}

/// `plannerIsReusable`: what one flush planned leaves nothing for the next.
#[test]
fn a_batcher_plans_again_after_every_flush() {
    let mut rng = Rng::from_seed(7);
    let mut batcher = DrawBatcher::new(VIEW);
    let mut scenes = Vec::new();
    let mut first = 0;
    for _ in 0..20 {
        let commands = scene(&mut rng, 300);
        for (number, command) in commands.iter().enumerate() {
            draw(&mut batcher, first + number, *command);
        }
        batcher.flush();
        first += commands.len();
        scenes.push(commands);
    }
    let list = batcher.finish();
    assert_eq!(list.stats.flushes, scenes.len());
    let mut batches = batches(&list).into_iter().peekable();
    let mut first = 0;
    for commands in scenes {
        let own = std::iter::from_fn(|| {
            let last = first + commands.len();
            batches.next_if(|(_, numbers)| numbers.iter().all(|number| *number < last))
        });
        let own: Vec<_> = own
            .map(|(key, numbers)| {
                let numbers = numbers.into_iter().map(|number| number - first);
                (key, numbers.collect())
            })
            .collect();
        verify(&own, &commands);
        first += commands.len();
    }
    assert_eq!(batches.next(), None);
}
