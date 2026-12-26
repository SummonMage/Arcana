//! S2 retains the reference block selection, including stable ties. Only the
//! much larger selected-token and shifted-window branches run on Vulkan.
use super::*;

// Each compressed key is used by every voxel. Store adjacent groups in
// adjacent lanes so LLVM can vectorize across groups, not across a floating
// point reduction. Accumulate each dot in the same order as CPU attend().
fn transpose_keys(keys: &[f32], groups: usize) -> Vec<f32> {
    let mut result = vec![0.; keys.len()];
    for (i, key) in keys.chunks_exact(KV).enumerate() {
        for (d, &value) in key.iter().enumerate() {
            result[d * groups + i] = value;
        }
    }
    result
}

fn compressed_head(
    query: &[f32],
    keys: &[f32],
    values: &[f32],
    head: usize,
    scratch: &mut [f32],
    scores: &mut [f32],
    output: &mut [f32],
) {
    let groups = scratch.len();
    scratch.fill(0.);
    for (&x, k) in query.iter().zip(keys[head * D * groups..].chunks_exact(groups)) {
        for (sum, &key) in scratch.iter_mut().zip(k) {
            *sum += x * key;
        }
    }
    for x in scratch.iter_mut() {
        *x /= (D as f32).sqrt();
    }
    let max = scratch.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    for x in scratch.iter_mut() {
        *x = (*x - max).exp();
    }
    let sum: f32 = scratch.iter().sum();
    let mut result = [0.; D];
    for ((score, &x), value) in scores.iter_mut().zip(scratch.iter()).zip(values.chunks_exact(KV)) {
        let weight = x / sum;
        *score += weight;
        let v = &value[head * D..(head + 1) * D];
        for j in 0..D {
            result[j] += weight * v[j];
        }
    }
    output.copy_from_slice(&result);
}

fn select(scores: &[f32], ids: &mut [usize], count: usize) {
    for (i, id) in ids.iter_mut().enumerate() {
        *id = i;
    }
    if count < ids.len() {
        ids.select_nth_unstable_by(count, |&a, &b| {
            scores[b].total_cmp(&scores[a]).then(a.cmp(&b))
        });
    }
    ids[..count].sort_unstable();
}

fn append_groups(table: &mut Vec<u32>, groups: &Groups, n: usize) -> Result<Vec<u32>> {
    ensure!(groups.group.len() == n, "wrong spatial partition length");
    let mut offsets = Vec::with_capacity(groups.rows.len());
    let mut seen = vec![false; n];
    for (id, members) in groups.rows.iter().enumerate() {
        ensure!(!members.is_empty(), "empty spatial group");
        offsets.push(u32::try_from(table.len())?);
        table.push(u32::try_from(members.len())?);
        for &i in members {
            ensure!(
                i < n && !seen[i] && groups.group[i] == id,
                "invalid spatial partition"
            );
            seen[i] = true;
            table.push(u32::try_from(i)?);
        }
    }
    ensure!(seen.into_iter().all(|s| s), "missing spatial token");
    u32::try_from(table.len())?;
    Ok(offsets)
}

pub(super) fn run(
    q: &[f32],
    k: &[f32],
    v: &[f32],
    ck: &[f32],
    cv: &[f32],
    gate: &[f32],
    blocks: &Groups,
    win: &Groups,
) -> Result<Vec<f32>> {
    let n = blocks.group.len();
    let groups = blocks.rows.len();
    ensure!(
        n > 0
            && groups > 0
            && q.len() == n * 1024
            && k.len() == n * KV
            && v.len() == k.len()
            && ck.len() == groups * KV
            && cv.len() == ck.len()
            && gate.len() == n * 3,
        "invalid spatial tensor dimensions"
    );
    let count = groups.min(8);
    let stride = count * 2 + 1;
    let mut table = vec![0; n * stride];
    let block_offsets = append_groups(&mut table, blocks, n)?;
    let window_offsets = append_groups(&mut table, win, n)?;
    let keys = transpose_keys(ck, groups);
    let mut compressed = vec![0.; q.len()];
    compressed
        .par_chunks_mut(1024)
        .zip(table[..n * stride].par_chunks_mut(stride))
        .enumerate()
        .for_each_init(
            || (vec![0.; groups], vec![0.; groups], vec![0; groups]),
            |(scratch, score, ids), (i, (row, indices))| {
            indices[2 * count] = window_offsets[win.group[i]];
            for h in 0..2 {
                score.fill(0.);
                let start = h * 16 * D;
                let queries = &q[1024 * i + start..1024 * i + start + 16 * D];
                for (dst, query) in row[start..].chunks_mut(D).zip(queries.chunks(D)) {
                    compressed_head(query, &keys, cv, h, scratch, score, dst);
                }
                select(score, ids, count);
                for (j, &id) in ids[..count].iter().enumerate() {
                    indices[h * count + j] = block_offsets[id];
                }
            }
        });
    arcana_device::spatial_dispatch(
        include_str!("direct3d_spatial.wgsl"),
        count,
        q,
        k,
        v,
        &compressed,
        gate,
        &table,
    )
}

#[test]
fn compressed_scores_preserve_all_heads_and_top_eight() {
    for n in [5, 8, 9, 32, 113, 511] {
        let data = |len, f: f32| (0..len).map(|i| (i as f32 * f).sin()).collect::<Vec<_>>();
        let cv = data(n * KV, 0.013);
        let q = data(1024, 0.077);
        for ck in [data(n * KV, 0.031), vec![0.; n * KV]] {
            let keys = transpose_keys(&ck, n);
            for h in 0..2 {
                let mut reference = vec![0.; n];
                let mut scores = vec![0.; n];
                let mut scratch = vec![0.; n];
                let mut ids = (0..n).collect::<Vec<_>>();
                for query in q[h * D * 16..].chunks_exact(D).take(16) {
                    let expected = attend(query, &ck, &cv, h * D, &ids, Some(&mut reference));
                    let mut output = [0.; D];
                    compressed_head(query, &keys, &cv, h, &mut scratch, &mut scores, &mut output);
                    assert_eq!(expected, output);
                    assert_eq!(reference, scores);
                }
                ids.sort_by(|&a, &b| reference[b].total_cmp(&reference[a]));
                ids.truncate(8);
                ids.sort_unstable();
                let mut selected = vec![usize::MAX; n];
                select(&scores, &mut selected, n.min(8));
                assert_eq!(&selected[..n.min(8)], ids);
            }
        }
    }
}

#[test]
#[ignore = "requires ARCANA_Q4_VULKAN=1 and a Vulkan adapter"]
fn sparse_three_branch_matches_reference() -> Result<()> {
    for (n, shift, ties) in [(17, 4, false), (17, 0, true), (5, 4, false)] {
        let coords: Vec<_> = (0..n).map(|i| [0, 0, i * 4]).collect();
        let blocks = Groups::new(&coords, 0);
        let win = Groups::new(&coords, shift);
        let data = |len, scale: f32| {
            (0..len)
                .map(|i| (i as f32 * scale).sin())
                .collect::<Vec<f32>>()
        };
        let q = data(n * 1024, 0.031);
        let k = data(n * KV, 0.071);
        let v = data(n * KV, 0.043);
        let ck = data(blocks.rows.len() * KV, if ties { 0. } else { 0.102 });
        let cv = data(ck.len(), 0.056);
        let gate = [0.31, 0.82, 0.52].repeat(n);
        let expected = Layout::cpu_branches(&q, &k, &v, &ck, &cv, &gate, &blocks.rows, &win);
        let actual = run(&q, &k, &v, &ck, &cv, &gate, &blocks, &win)?;
        assert_eq!(expected.len(), actual.len());
        let mut max = 0.0f32;
        for (&a, b) in actual.iter().zip(expected) {
            let delta = (a - b).abs();
            assert!(delta.is_finite());
            max = max.max(delta);
        }
        eprintln!("S2 spatial {n} shift {shift} ties {ties}: maximum absolute error {max}");
        assert!(max < 0.001);
        assert!(run(&q, &k, &v, &ck, &cv, &gate[1..], &blocks, &win).is_err());
    }
    Ok(())
}
