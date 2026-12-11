//! Storage/read-path benchmarks for the content-addressed blob store.
//!
//! The hot path is [`Store`]: every ingest hashes, dedups, and atomically
//! renames a blob; every read resolves the sharded path and copies bytes out;
//! the scrubber re-reads and re-hashes to detect bit rot. Groups:
//!
//! - `cas/hash`   — BLAKE3 over 1 KiB / 64 KiB / 1 MiB payloads
//! - `cas/put`    — full ingest (hash → dedup check → write → rename) into a
//!   fresh store per iteration; dedup would otherwise turn every repeat into
//!   a no-op
//! - `cas/get`    — full read of a stored blob
//! - `cas/verify` — read + re-hash, the bit-rot detector
//!
//! Payloads are deterministic splitmix64 fills (no RNG): incompressible, and
//! distinct seeds always yield distinct buffers and hashes.
//!
//! Run everything: `cargo bench`
//! Run one group:  `cargo bench --bench cas_bench -- cas/put`

// Benchmarks exercise only fixed happy-path inputs; unwraps here surface
// as benchmark failures, never as production behavior.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation
)]

use std::hint::black_box;

use aperture_cas::{hash_bytes, Store};
use criterion::{criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, Throughput};
use tempfile::TempDir;

/// (bytes, label) for every measured object size.
const SIZES: &[(usize, &str)] = &[(1024, "1KiB"), (64 * 1024, "64KiB"), (1024 * 1024, "1MiB")];

/// Deterministic splitmix64 fill. The mix is bijective in `seed`, so
/// distinct seeds always yield distinct buffers and hashes.
fn gen_data(size: usize, seed: u64) -> Vec<u8> {
    let mut buf = vec![0u8; size];
    let mut state = seed;
    for chunk in buf.chunks_mut(8) {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut word = state;
        word = (word ^ (word >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        word ^= word >> 31;
        for (i, byte) in chunk.iter_mut().enumerate() {
            *byte = (word >> (i * 8)) as u8;
        }
    }
    buf
}

fn bench_hash(c: &mut Criterion) {
    let mut group = c.benchmark_group("cas/hash");
    for &(size, label) in SIZES {
        group.throughput(Throughput::Bytes(size as u64));
        let data = gen_data(size, 1);
        group.bench_with_input(BenchmarkId::from_parameter(label), &data, |b, data| {
            b.iter(|| black_box(hash_bytes(black_box(data))));
        });
    }
    group.finish();
}

fn bench_put(c: &mut Criterion) {
    let mut group = c.benchmark_group("cas/put");
    for &(size, label) in SIZES {
        group.throughput(Throughput::Bytes(size as u64));
        let data = gen_data(size, 2);
        group.bench_with_input(BenchmarkId::from_parameter(label), &data, |b, data| {
            b.iter_batched(
                || {
                    let dir = TempDir::new().unwrap();
                    let store = Store::open(dir.path()).unwrap();
                    (dir, store)
                },
                |(_dir, store)| black_box(store.put_bytes(black_box(data)).unwrap()),
                BatchSize::PerIteration,
            );
        });
    }
    group.finish();
}

fn bench_get(c: &mut Criterion) {
    let mut group = c.benchmark_group("cas/get");
    for &(size, label) in SIZES {
        group.throughput(Throughput::Bytes(size as u64));
        let data = gen_data(size, 3);
        let dir = TempDir::new().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let (address, _) = store.put_bytes(&data).unwrap();
        group.bench_with_input(
            BenchmarkId::from_parameter(label),
            &address,
            |b, address| {
                b.iter(|| black_box(store.get_bytes(black_box(address)).unwrap()));
            },
        );
    }
    group.finish();
}

fn bench_verify(c: &mut Criterion) {
    let mut group = c.benchmark_group("cas/verify");
    for &(size, label) in SIZES {
        group.throughput(Throughput::Bytes(size as u64));
        let data = gen_data(size, 4);
        let dir = TempDir::new().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let (address, _) = store.put_bytes(&data).unwrap();
        group.bench_with_input(
            BenchmarkId::from_parameter(label),
            &address,
            |b, address| {
                b.iter(|| black_box(store.verify(black_box(address)).unwrap()));
            },
        );
    }
    group.finish();
}

criterion_group!(benches, bench_hash, bench_put, bench_get, bench_verify);
criterion_main!(benches);
