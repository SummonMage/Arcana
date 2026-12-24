//! Repair Hunyuan's decoded volume before extracting its zero isosurface.

use anyhow::{ensure, Result};

pub(super) fn watertight(mut logits: Vec<f32>, side: usize) -> Result<Vec<f32>> {
    for value in &mut logits {
        *value = value.tanh();
    }
    gaussian(&mut logits, side, 0.74);
    let mut solid: Vec<_> = logits.iter().map(|&v| v > -0.27).collect();
    drop(logits);

    // Closing seals narrow breaks. Union with the original so erosion does
    // not throw away thin features or clip the shape at the edge of the grid.
    let mut closed = solid.clone();
    let mut scratch = vec![false; solid.len()];
    for dilate in [true, true, false, false] {
        for (i, value) in scratch.iter_mut().enumerate() {
            let mut adjacent = neighbors(i, side);
            *value = if dilate {
                closed[i] || adjacent.flatten().any(|j| closed[j])
            } else {
                closed[i] && adjacent.all(|j| j.is_some_and(|j| closed[j]))
            };
        }
        std::mem::swap(&mut closed, &mut scratch);
    }
    for (value, added) in solid.iter_mut().zip(closed) {
        *value |= added;
    }

    retain_main_solid(&mut solid, side)?;

    // Only empty voxels reachable from the outside stay empty.
    scratch.fill(false);
    let mut pending = Vec::new();
    for i in 0..solid.len() {
        if !solid[i] && boundary(i, side) {
            scratch[i] = true;
            pending.push(i);
        }
    }
    while let Some(i) = pending.pop() {
        for j in neighbors(i, side).flatten() {
            if !solid[j] && !scratch[j] {
                scratch[j] = true;
                pending.push(j);
            }
        }
    }
    ensure!(
        scratch.contains(&true),
        "Hunyuan did not decode an exterior volume"
    );
    for (value, exterior) in solid.iter_mut().zip(scratch) {
        *value = !exterior;
    }

    // Smooth geometric distances rather than logits so confidence spikes in
    // the decoder do not leave terraces on the surface.
    let mut field = squared_distance(&solid, side, false);
    let inside = squared_distance(&solid, side, true);
    for (value, other) in field.iter_mut().zip(inside) {
        *value = value.sqrt() - other.sqrt();
    }
    gaussian(&mut field, side, 0.85);
    for value in &mut field {
        let shifted = *value + 0.19;
        // Avoid crossings that collapse onto grid vertices in float space.
        *value = shifted.abs().max(1e-4).copysign(shifted);
    }
    Ok(field)
}

fn retain_main_solid(solid: &mut [bool], side: usize) -> Result<()> {
    let mut labels = vec![0; solid.len()];
    let mut pending = Vec::new();
    let mut label = 0;
    let mut largest = (0, 0);
    for seed in 0..solid.len() {
        if !solid[seed] || labels[seed] != 0 {
            continue;
        }
        label += 1;
        labels[seed] = label;
        pending.push(seed);
        let mut size = 0;
        while let Some(i) = pending.pop() {
            size += 1;
            for j in neighbors(i, side).flatten() {
                if solid[j] && labels[j] == 0 {
                    labels[j] = label;
                    pending.push(j);
                }
            }
        }
        if size > largest.0 {
            largest = (size, label);
        }
    }
    ensure!(largest.0 > 0, "Hunyuan did not decode a solid volume");
    for (value, label) in solid.iter_mut().zip(labels) {
        *value = label == largest.1;
    }
    Ok(())
}

fn neighbors(i: usize, side: usize) -> impl Iterator<Item = Option<usize>> {
    [1, side, side * side].into_iter().flat_map(move |stride| {
        let axis = i / stride % side;
        [
            (axis > 0).then(|| i - stride),
            (axis + 1 < side).then(|| i + stride),
        ]
    })
}

fn boundary(i: usize, side: usize) -> bool {
    [1, side, side * side].into_iter().any(|stride| {
        let axis = i / stride % side;
        axis == 0 || axis + 1 == side
    })
}

pub(super) fn seal_boundary(field: &mut [f32], side: usize) {
    for (i, value) in field.iter_mut().enumerate() {
        if boundary(i, side) {
            *value = value.min(-1e-4);
        }
    }
}

fn gaussian(field: &mut Vec<f32>, side: usize, sigma: f64) {
    let radius = (4. * sigma).round() as isize;
    let mut kernel: Vec<_> = (-radius..=radius)
        .map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp())
        .collect();
    let total: f64 = kernel.iter().sum();
    kernel.iter_mut().for_each(|weight| *weight /= total);
    let mut scratch = vec![0.; field.len()];
    for stride in [side * side, side, 1] {
        for (i, value) in scratch.iter_mut().enumerate() {
            let axis = i / stride % side;
            let start = i - axis * stride;
            let side = side as isize;
            *value = (-radius..=radius)
                .zip(&kernel)
                .map(|(offset, weight)| {
                    let p = (axis as isize + offset).rem_euclid(2 * side);
                    let reflected = p.min(2 * side - 1 - p) as usize;
                    weight * f64::from(field[start + reflected * stride])
                })
                .sum::<f64>() as f32;
        }
        std::mem::swap(field, &mut scratch);
    }
}

fn squared_distance(solid: &[bool], side: usize, target: bool) -> Vec<f32> {
    let far = (3 * side * side) as f32;
    let mut distances: Vec<_> = solid
        .iter()
        .map(|&value| if value == target { 0. } else { far })
        .collect();
    let mut sites = vec![0; side];
    let mut limits = vec![0.; side + 1];
    let mut line = vec![0.; side];
    // Along each axis, the minimum of f(q) + (p-q)^2 is the lower
    // envelope of parabolas. Storing the envelope makes each line linear.
    for stride in [1, side, side * side] {
        for base in (0..distances.len()).filter(|i| i / stride % side == 0) {
            for (q, value) in line.iter_mut().enumerate() {
                *value = distances[base + q * stride];
            }
            let mut k = 0;
            sites[0] = 0;
            limits[0] = f32::NEG_INFINITY;
            limits[1] = f32::INFINITY;
            for q in 1..side {
                let crossing =
                    |p: usize| (line[q] - line[p] + (q * q - p * p) as f32) / (2 * (q - p)) as f32;
                let mut cross = crossing(sites[k]);
                while cross <= limits[k] {
                    k -= 1;
                    cross = crossing(sites[k]);
                }
                k += 1;
                sites[k] = q;
                limits[k] = cross;
                limits[k + 1] = f32::INFINITY;
            }
            k = 0;
            for q in 0..side {
                while limits[k + 1] < q as f32 {
                    k += 1;
                }
                let delta = q.abs_diff(sites[k]);
                distances[base + q * stride] = line[sites[k]] + (delta * delta) as f32;
            }
        }
    }
    distances
}
