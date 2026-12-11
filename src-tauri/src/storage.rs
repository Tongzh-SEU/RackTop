use crate::models::GpuTelemetryRanges;
use crate::disk_scan::{DiskScanState, MountScanStatus};
use crate::models::{
    AppSettings, HistoryHeatmapPoint, HistoryPoint, IdleReservation, Project, ProjectDraft, SshHop,
    ProjectTarget, Server, ServerDraft, ServerNotificationSettings, Snapshot, UsageDistribution,
    UsagePoint, UsageUserAggregate,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, MAIN_DB, params};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Mutex,
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const REMOTE_CLEANUP_TTL_SECONDS: i64 = 86_400;
const RAW_HISTORY_SECONDS: i64 = 3 * 60 * 60;
const TREND_HISTORY_SECONDS: i64 = 72 * 60 * 60;
const LONG_HISTORY_BUCKET_SECONDS: i64 = 10 * 60;

#[derive(Debug, Clone)]
pub struct RemoteCleanupTask {
    pub server: Server,
    pub expires_at: i64,
    pub managed_public_key: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CredentialReclaimTask {
    identity_files: Vec<String>,
    hops: Vec<SshHop>,
}

pub struct Database {
    connection: Mutex<Connection>,
    session_passwords: Mutex<HashMap<String, String>>,
    credential_errors: Mutex<HashMap<String, String>>,
    path: PathBuf,
    maintenance: AtomicBool,
}

#[derive(Default)]
struct HeatmapAccumulator {
    sample_count: i64,
    cpu_sum: f64,
    memory_sum: f64,
    gpu_utilizations: HashMap<String, (f64, i64)>,
    gpu_memory_utilizations: HashMap<String, (f64, i64)>,
}

#[derive(Default)]
struct HourlyHistoryBucket {
    sample_count: i64,
    cpu_sum: f64,
    memory_sum: f64,
    gpu_utilization_sums: HashMap<String, f64>,
    gpu_utilization_counts: HashMap<String, i64>,
    gpu_memory_sums: HashMap<String, f64>,
    gpu_memory_counts: HashMap<String, i64>,
}

struct StoredHistorySample {
    cpu_utilization: f64,
    memory_utilization: f64,
    gpu_utilizations: HashMap<String, f64>,
    gpu_memory_utilizations: HashMap<String, f64>,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompactedHistoryRange {
    #[serde(default, flatten)]
    telemetry_ranges: GpuTelemetryRanges,
    #[serde(default)]
    history_range_version: u8,
    #[serde(default)]
    sample_count: i64,
    #[serde(default)]
    cpu_min: f64,
    #[serde(default)]
    cpu_max: f64,
    #[serde(default)]
    memory_min: f64,
    #[serde(default)]
    memory_max: f64,
    #[serde(default)]
    swap_min: f64,
    #[serde(default)]
    swap_max: f64,
    #[serde(default)]
    gpu_mins: HashMap<String, f64>,
    #[serde(default)]
    gpu_maxes: HashMap<String, f64>,
    #[serde(default)]
    gpu_memory_mins: HashMap<String, f64>,
    #[serde(default)]
    gpu_memory_maxes: HashMap<String, f64>,
    #[serde(default)]
    gpu_temperatures: HashMap<String, f64>,
    #[serde(default)]
    gpu_power: HashMap<String, f64>,
    #[serde(default)]
    gpu_fan: HashMap<String, Option<f64>>,
    #[serde(default)]
    gpu_temperature_counts: HashMap<String, i64>,
    #[serde(default)]
    gpu_power_counts: HashMap<String, i64>,
    #[serde(default)]
    gpu_fan_counts: HashMap<String, i64>,
}

#[derive(Default)]
struct TrendHistoryBucket {
    telemetry_ranges: GpuTelemetryRanges,
    missing_temperature_ranges: HashSet<String>,
    missing_power_ranges: HashSet<String>,
    missing_fan_ranges: HashSet<String>,
    row_count: i64,
    sample_count: i64,
    cpu_sum: f64,
    memory_sum: f64,
    swap_sum: f64,
    cpu_min: Option<f64>,
    cpu_max: Option<f64>,
    memory_min: Option<f64>,
    memory_max: Option<f64>,
    swap_min: Option<f64>,
    swap_max: Option<f64>,
    gpu_utilization_sums: HashMap<String, f64>,
    gpu_utilization_counts: HashMap<String, i64>,
    gpu_mins: HashMap<String, f64>,
    gpu_maxes: HashMap<String, f64>,
    gpu_memory_sums: HashMap<String, f64>,
    gpu_memory_counts: HashMap<String, i64>,
    gpu_memory_mins: HashMap<String, f64>,
    gpu_memory_maxes: HashMap<String, f64>,
    gpu_temperature_sums: HashMap<String, f64>,
    gpu_temperature_counts: HashMap<String, i64>,
    gpu_power_sums: HashMap<String, f64>,
    gpu_power_counts: HashMap<String, i64>,
    gpu_fan_sums: HashMap<String, f64>,
    gpu_fan_counts: HashMap<String, i64>,
}

fn hour_start(timestamp: i64) -> i64 {
    timestamp - timestamp.rem_euclid(3_600)
}

// Sources remain separate from the public hourly table so a later, fuller
// rollup can replace its previous contribution instead of being added to it.
// Kinds: 0 remote minute, 1 remote hour, 2 local minute, 3 opaque legacy
// aggregate, 4 legacy aggregate known to contain only local samples.
fn prepare_usage_reconciliation(connection: &Connection) -> Result<(), String> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage_sources (
           server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,hour INTEGER NOT NULL,
           gpu_uuid TEXT NOT NULL,username TEXT NOT NULL,kind INTEGER NOT NULL,
           active_seconds INTEGER NOT NULL,memory_mb_seconds REAL NOT NULL,coverage_seconds INTEGER NOT NULL,
           PRIMARY KEY(server_id,timestamp,gpu_uuid,username,kind),
           FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS idx_usage_sources_hour ON usage_sources(server_id,hour);
         CREATE TABLE IF NOT EXISTS usage_legacy_minutes (
           server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,PRIMARY KEY(server_id,timestamp),
           FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS usage_legacy_minute_sources (
           server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,gpu_uuid TEXT NOT NULL,username TEXT NOT NULL,
           PRIMARY KEY(server_id,timestamp,gpu_uuid,username),
           FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS usage_reconciled (
           server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,gpu_uuid TEXT NOT NULL,username TEXT NOT NULL,
           active_seconds INTEGER NOT NULL,memory_mb_seconds REAL NOT NULL,coverage_seconds INTEGER NOT NULL,
           PRIMARY KEY(server_id,timestamp,gpu_uuid,username),
           FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );"
    ).map_err(|error| error.to_string())?;
    // Previous builds wrote server-wide markers that cannot safely identify
    // which GPU/user source was already included in a legacy aggregate.
    connection.execute("DELETE FROM usage_legacy_minutes", []).map_err(|error| error.to_string())?;
    Ok(())
}

// Preserve existing aggregates, including writes made by a downgraded binary.
// Historical remote aggregates cannot be split back into individual minutes:
// retain them as a coverage floor rather than guessing or adding them twice.
fn capture_existing_usage(connection: &Connection, server_id: &str, hour: i64) -> Result<(), String> {
    let changed = {
        let mut statement = connection.prepare(
            "SELECT u.gpu_uuid,u.username,u.active_seconds,u.memory_mb_seconds,u.coverage_seconds,
               EXISTS(SELECT 1 FROM usage_sources s WHERE s.server_id=u.server_id AND s.hour=u.timestamp
                 AND s.gpu_uuid=u.gpu_uuid AND s.username=u.username),
               EXISTS(SELECT 1 FROM usage_sources s WHERE s.server_id=u.server_id AND s.hour=u.timestamp
                 AND s.gpu_uuid=u.gpu_uuid AND s.username=u.username AND s.kind IN (1,3)),
               EXISTS(SELECT 1 FROM remote_usage_hours h WHERE h.server_id=u.server_id AND h.timestamp=u.timestamp)
             FROM usage_buckets u LEFT JOIN usage_reconciled r
               USING(server_id,timestamp,gpu_uuid,username)
             WHERE u.server_id=?1 AND u.timestamp=?2 AND (r.server_id IS NULL
               OR u.active_seconds<>r.active_seconds OR u.memory_mb_seconds<>r.memory_mb_seconds
               OR u.coverage_seconds<>r.coverage_seconds)",
        ).map_err(|error| error.to_string())?;
        statement.query_map(params![server_id,hour], |row| Ok((
            row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,i64>(2)?,
            row.get::<_,f64>(3)?,row.get::<_,i64>(4)?,row.get::<_,bool>(5)?,
            row.get::<_,bool>(6)?,row.get::<_,bool>(7)?,
        ))).map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>,_>>().map_err(|error| error.to_string())?
    };
    // Legacy writes have no provenance, but the public aggregate still tells us
    // exactly which GPU/user changed. Rebase only that series and retain every
    // untouched minute/hour source in the same hour.
    for (gpu,user,active,memory,coverage,had_sources,had_hourly_source,has_legacy_hour_claim) in changed {
        let kind = if had_hourly_source || (!had_sources && has_legacy_hour_claim) { 3 } else { 4 };
        connection.execute(
            "INSERT OR IGNORE INTO usage_legacy_minute_sources(server_id,timestamp,gpu_uuid,username)
             SELECT server_id,timestamp,gpu_uuid,username FROM usage_sources
             WHERE server_id=?1 AND hour=?2 AND gpu_uuid=?3 AND username=?4 AND kind=0",
            params![server_id,hour,gpu,user],
        ).map_err(|error| error.to_string())?;
        connection.execute(
            "DELETE FROM usage_sources WHERE server_id=?1 AND hour=?2 AND gpu_uuid=?3 AND username=?4",
            params![server_id,hour,gpu,user],
        ).map_err(|error| error.to_string())?;
        connection.execute(
            "INSERT INTO usage_sources(server_id,timestamp,hour,gpu_uuid,username,kind,active_seconds,memory_mb_seconds,coverage_seconds)
             VALUES(?1,?2,?2,?3,?4,?5,?6,?7,?8)",
            params![server_id,hour,gpu,user,kind,active,memory,coverage],
        ).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn record_usage_source(connection: &Connection, server_id: &str, point: &UsagePoint, kind: i64) -> Result<(), String> {
    connection.execute(
        "INSERT INTO usage_sources(server_id,timestamp,hour,gpu_uuid,username,kind,active_seconds,memory_mb_seconds,coverage_seconds)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(server_id,timestamp,gpu_uuid,username,kind) DO UPDATE SET
           active_seconds=excluded.active_seconds,memory_mb_seconds=excluded.memory_mb_seconds,coverage_seconds=excluded.coverage_seconds
         WHERE excluded.coverage_seconds>usage_sources.coverage_seconds",
        params![server_id,point.timestamp,hour_start(point.timestamp),point.gpu_uuid,point.username,kind,point.active_seconds,point.memory_mb_seconds,point.coverage_seconds],
    ).map_err(|error| error.to_string())?;
    Ok(())
}

fn reconcile_usage_hour(connection: &Connection, server_id: &str, hour: i64) -> Result<usize, String> {
    // Minutes (including a pre-ledger minute-only baseline) form one candidate.
    // Hourly and opaque legacy totals are competing candidates, never additive.
    let mut statement = connection.prepare(
        "WITH candidates AS (
           SELECT gpu_uuid,username,SUM(active_seconds) active,SUM(memory_mb_seconds) memory,SUM(coverage_seconds) coverage,0 priority
           FROM usage_sources WHERE server_id=?1 AND hour=?2 AND kind IN (0,2,4) GROUP BY gpu_uuid,username
           UNION ALL
           SELECT gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds,CASE kind WHEN 3 THEN 2 ELSE 1 END
           FROM usage_sources WHERE server_id=?1 AND hour=?2 AND kind IN (1,3)
         ), ranked AS (SELECT *,ROW_NUMBER() OVER(PARTITION BY gpu_uuid,username ORDER BY coverage DESC,priority DESC) rank FROM candidates)
         SELECT gpu_uuid,username,active,memory,coverage FROM ranked WHERE rank=1"
    ).map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![server_id,hour], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,i64>(2)?,row.get::<_,f64>(3)?,row.get::<_,i64>(4)?)))
        .map_err(|error| error.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|error| error.to_string())?;
    let mut changed = 0;
    for (gpu,user,active,memory,coverage) in rows {
        changed += connection.execute(
            "INSERT INTO usage_buckets(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(server_id,timestamp,gpu_uuid,username) DO UPDATE SET active_seconds=excluded.active_seconds,memory_mb_seconds=excluded.memory_mb_seconds,coverage_seconds=excluded.coverage_seconds
             WHERE usage_buckets.active_seconds<>excluded.active_seconds OR usage_buckets.memory_mb_seconds<>excluded.memory_mb_seconds OR usage_buckets.coverage_seconds<>excluded.coverage_seconds",
            params![server_id,hour,gpu,user,active,memory,coverage],
        ).map_err(|error| error.to_string())?;
        connection.execute(
            "INSERT INTO usage_reconciled(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(server_id,timestamp,gpu_uuid,username) DO UPDATE SET active_seconds=excluded.active_seconds,memory_mb_seconds=excluded.memory_mb_seconds,coverage_seconds=excluded.coverage_seconds",
            params![server_id,hour,gpu,user,active,memory,coverage],
        ).map_err(|error| error.to_string())?;
    }
    Ok(changed)
}

fn prune_usage_sources(connection: &Connection, server_id: &str, cutoff: i64) -> Result<(), String> {
    for (table,time_column) in [("usage_sources","hour"),("usage_reconciled","timestamp"),("usage_legacy_minutes","timestamp"),("usage_legacy_minute_sources","timestamp")] {
        connection.execute(&format!("DELETE FROM {table} WHERE server_id=?1 AND {time_column}<?2"), params![server_id,cutoff]).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn bucket_start(timestamp: i64, bucket_seconds: i64) -> i64 {
    timestamp - timestamp.rem_euclid(bucket_seconds)
}

fn merge_min(target: &mut Option<f64>, value: f64) {
    *target = Some(target.map_or(value, |current| current.min(value)));
}
fn merge_max(target: &mut Option<f64>, value: f64) {
    *target = Some(target.map_or(value, |current| current.max(value)));
}
fn merge_map_min(target: &mut HashMap<String, f64>, values: &HashMap<String, f64>) {
    for (key, value) in values {
        target
            .entry(key.clone())
            .and_modify(|current| *current = current.min(*value))
            .or_insert(*value);
    }
}
fn merge_map_max(target: &mut HashMap<String, f64>, values: &HashMap<String, f64>) {
    for (key, value) in values {
        target
            .entry(key.clone())
            .and_modify(|current| *current = current.max(*value))
            .or_insert(*value);
    }
}

fn add_trend_sample(
    bucket: &mut TrendHistoryBucket,
    cpu: f64,
    memory: f64,
    swap: f64,
    gpu_json: &str,
    gpu_memory_json: &str,
    payload_json: &str,
) {
    let range: CompactedHistoryRange = serde_json::from_str(payload_json).unwrap_or_default();
    let snapshot: Option<Snapshot> = serde_json::from_str(payload_json).ok();
    let weight = if range.history_range_version == 1 {
        range.sample_count.max(1)
    } else {
        1
    };
    let gpu_values: HashMap<String, f64> = serde_json::from_str(gpu_json).unwrap_or_default();
    let gpu_memory_values: HashMap<String, f64> =
        serde_json::from_str(gpu_memory_json).unwrap_or_default();
    let temperatures = snapshot
        .as_ref()
        .map(|value| {
            value
                .gpus
                .iter()
                .map(|gpu| (gpu.uuid.clone(), gpu.temperature_celsius))
                .collect()
        })
        .unwrap_or_else(|| range.gpu_temperatures.clone());
    let power = snapshot
        .as_ref()
        .map(|value| {
            value
                .gpus
                .iter()
                .map(|gpu| (gpu.uuid.clone(), gpu.power_watts))
                .collect()
        })
        .unwrap_or_else(|| range.gpu_power.clone());
    let fan = snapshot
        .as_ref()
        .map(|value| {
            value
                .gpus
                .iter()
                .filter_map(|gpu| gpu.fan_speed_percent.map(|speed| (gpu.uuid.clone(), speed)))
                .collect()
        })
        .unwrap_or_else(|| {
            range
                .gpu_fan
                .iter()
                .filter_map(|(uuid, speed)| speed.map(|value| (uuid.clone(), value)))
                .collect()
        });
    bucket.row_count += 1;
    bucket.sample_count += weight;
    bucket.cpu_sum += cpu * weight as f64;
    bucket.memory_sum += memory * weight as f64;
    bucket.swap_sum += swap * weight as f64;
    merge_min(
        &mut bucket.cpu_min,
        if range.history_range_version == 1 {
            range.cpu_min
        } else {
            cpu
        },
    );
    merge_max(
        &mut bucket.cpu_max,
        if range.history_range_version == 1 {
            range.cpu_max
        } else {
            cpu
        },
    );
    merge_min(
        &mut bucket.memory_min,
        if range.history_range_version == 1 {
            range.memory_min
        } else {
            memory
        },
    );
    merge_max(
        &mut bucket.memory_max,
        if range.history_range_version == 1 {
            range.memory_max
        } else {
            memory
        },
    );
    merge_min(
        &mut bucket.swap_min,
        if range.history_range_version == 1 {
            range.swap_min
        } else {
            swap
        },
    );
    merge_max(
        &mut bucket.swap_max,
        if range.history_range_version == 1 {
            range.swap_max
        } else {
            swap
        },
    );
    adjust_metric_totals(
        &mut bucket.gpu_utilization_sums,
        &mut bucket.gpu_utilization_counts,
        &gpu_values,
        weight,
    );
    adjust_metric_totals(
        &mut bucket.gpu_memory_sums,
        &mut bucket.gpu_memory_counts,
        &gpu_memory_values,
        weight,
    );
    merge_map_min(
        &mut bucket.gpu_mins,
        if range.history_range_version == 1 {
            &range.gpu_mins
        } else {
            &gpu_values
        },
    );
    merge_map_max(
        &mut bucket.gpu_maxes,
        if range.history_range_version == 1 {
            &range.gpu_maxes
        } else {
            &gpu_values
        },
    );
    merge_map_min(
        &mut bucket.gpu_memory_mins,
        if range.history_range_version == 1 {
            &range.gpu_memory_mins
        } else {
            &gpu_memory_values
        },
    );
    merge_map_max(
        &mut bucket.gpu_memory_maxes,
        if range.history_range_version == 1 {
            &range.gpu_memory_maxes
        } else {
            &gpu_memory_values
        },
    );
    add_telemetry_totals(
        &mut bucket.gpu_temperature_sums,
        &mut bucket.gpu_temperature_counts,
        &temperatures,
        &range.gpu_temperature_counts,
        weight,
    );
    add_telemetry_totals(
        &mut bucket.gpu_power_sums,
        &mut bucket.gpu_power_counts,
        &power,
        &range.gpu_power_counts,
        weight,
    );
    add_telemetry_totals(
        &mut bucket.gpu_fan_sums,
        &mut bucket.gpu_fan_counts,
        &fan,
        &range.gpu_fan_counts,
        weight,
    );
    let ranges = snapshot
        .as_ref()
        .map(GpuTelemetryRanges::from_snapshot)
        .unwrap_or_else(|| range.telemetry_ranges.clone());
    merge_telemetry_range(
        &mut bucket.telemetry_ranges.gpu_temperature_mins,
        &mut bucket.telemetry_ranges.gpu_temperature_maxes,
        &mut bucket.missing_temperature_ranges,
        &temperatures,
        &ranges.gpu_temperature_mins,
        &ranges.gpu_temperature_maxes,
    );
    merge_telemetry_range(
        &mut bucket.telemetry_ranges.gpu_power_mins,
        &mut bucket.telemetry_ranges.gpu_power_maxes,
        &mut bucket.missing_power_ranges,
        &power,
        &ranges.gpu_power_mins,
        &ranges.gpu_power_maxes,
    );
    merge_telemetry_range(
        &mut bucket.telemetry_ranges.gpu_fan_mins,
        &mut bucket.telemetry_ranges.gpu_fan_maxes,
        &mut bucket.missing_fan_ranges,
        &fan,
        &ranges.gpu_fan_mins,
        &ranges.gpu_fan_maxes,
    );
}

fn add_telemetry_totals(
    sums: &mut HashMap<String, f64>,
    counts: &mut HashMap<String, i64>,
    values: &HashMap<String, f64>,
    source_counts: &HashMap<String, i64>,
    fallback_weight: i64,
) {
    for (uuid, value) in values {
        let count = source_counts
            .get(uuid)
            .copied()
            .unwrap_or(fallback_weight)
            .max(1);
        *sums.entry(uuid.clone()).or_default() += value * count as f64;
        *counts.entry(uuid.clone()).or_default() += count;
    }
}

// A legacy average cannot stand in for an unknown extreme, including when
// mixed with newer samples in a larger bucket.
fn merge_telemetry_range(
    mins: &mut HashMap<String, f64>,
    maxes: &mut HashMap<String, f64>,
    missing: &mut HashSet<String>,
    values: &HashMap<String, f64>,
    source_mins: &HashMap<String, f64>,
    source_maxes: &HashMap<String, f64>,
) {
    for uuid in values.keys() {
        if let (Some(min), Some(max)) = (source_mins.get(uuid), source_maxes.get(uuid)) {
            if !missing.contains(uuid) && min.is_finite() && max.is_finite() && min <= max {
                mins.entry(uuid.clone())
                    .and_modify(|value| *value = value.min(*min))
                    .or_insert(*min);
                maxes
                    .entry(uuid.clone())
                    .and_modify(|value| *value = value.max(*max))
                    .or_insert(*max);
                continue;
            }
        }
        missing.insert(uuid.clone());
        mins.remove(uuid);
        maxes.remove(uuid);
    }
}

fn insert_compacted_trend(
    connection: &Connection,
    server_id: &str,
    timestamp: i64,
    bucket: &TrendHistoryBucket,
) -> Result<(), String> {
    let samples = bucket.sample_count.max(1) as f64;
    let gpu_utilizations: HashMap<String, f64> = bucket
        .gpu_utilization_sums
        .iter()
        .filter_map(|(uuid, sum)| {
            let count = bucket
                .gpu_utilization_counts
                .get(uuid)
                .copied()
                .unwrap_or_default();
            (count > 0).then_some((uuid.clone(), sum / count as f64))
        })
        .collect();
    let gpu_memory_utilizations: HashMap<String, f64> = bucket
        .gpu_memory_sums
        .iter()
        .filter_map(|(uuid, sum)| {
            let count = bucket
                .gpu_memory_counts
                .get(uuid)
                .copied()
                .unwrap_or_default();
            (count > 0).then_some((uuid.clone(), sum / count as f64))
        })
        .collect();
    let averages = |sums: &HashMap<String, f64>, counts: &HashMap<String, i64>| {
        sums.iter()
            .filter_map(|(uuid, sum)| {
                counts
                    .get(uuid)
                    .copied()
                    .filter(|count| *count > 0)
                    .map(|count| (uuid.clone(), sum / count as f64))
            })
            .collect::<HashMap<_, _>>()
    };
    let temperature = averages(&bucket.gpu_temperature_sums, &bucket.gpu_temperature_counts);
    let power = averages(&bucket.gpu_power_sums, &bucket.gpu_power_counts);
    let fan = averages(&bucket.gpu_fan_sums, &bucket.gpu_fan_counts)
        .into_iter()
        .map(|(uuid, value)| (uuid, Some(value)))
        .collect::<HashMap<_, _>>();
    let range = CompactedHistoryRange {
        gpu_temperature_counts: bucket.gpu_temperature_counts.clone(),
        gpu_power_counts: bucket.gpu_power_counts.clone(),
        gpu_fan_counts: bucket.gpu_fan_counts.clone(),
        telemetry_ranges: bucket.telemetry_ranges.clone(),
        history_range_version: 1,
        sample_count: bucket.sample_count,
        cpu_min: bucket.cpu_min.unwrap_or_default(),
        cpu_max: bucket.cpu_max.unwrap_or_default(),
        memory_min: bucket.memory_min.unwrap_or_default(),
        memory_max: bucket.memory_max.unwrap_or_default(),
        swap_min: bucket.swap_min.unwrap_or_default(),
        swap_max: bucket.swap_max.unwrap_or_default(),
        gpu_mins: bucket.gpu_mins.clone(),
        gpu_maxes: bucket.gpu_maxes.clone(),
        gpu_memory_mins: bucket.gpu_memory_mins.clone(),
        gpu_memory_maxes: bucket.gpu_memory_maxes.clone(),
        gpu_temperatures: temperature,
        gpu_power: power,
        gpu_fan: fan,
    };
    connection.execute(
        "INSERT INTO snapshots(server_id,timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,payload_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![server_id, timestamp, bucket.cpu_sum / samples, bucket.memory_sum / samples, bucket.swap_sum / samples, serde_json::to_string(&gpu_utilizations).map_err(|error| error.to_string())?, serde_json::to_string(&gpu_memory_utilizations).map_err(|error| error.to_string())?, serde_json::to_string(&range).map_err(|error| error.to_string())?],
    ).map_err(|error| error.to_string())?;
    Ok(())
}

fn trend_history_point(timestamp: i64, bucket: TrendHistoryBucket) -> HistoryPoint {
    let samples = bucket.sample_count.max(1) as f64;
    let gpu_utilizations = bucket
        .gpu_utilization_sums
        .iter()
        .filter_map(|(uuid, sum)| {
            let count = bucket
                .gpu_utilization_counts
                .get(uuid)
                .copied()
                .unwrap_or_default();
            (count > 0).then_some((uuid.clone(), sum / count as f64))
        })
        .collect();
    let gpu_memory_utilizations = bucket
        .gpu_memory_sums
        .iter()
        .filter_map(|(uuid, sum)| {
            let count = bucket
                .gpu_memory_counts
                .get(uuid)
                .copied()
                .unwrap_or_default();
            (count > 0).then_some((uuid.clone(), sum / count as f64))
        })
        .collect();
    let averages = |sums: &HashMap<String, f64>, counts: &HashMap<String, i64>| {
        sums.iter()
            .filter_map(|(uuid, sum)| {
                counts
                    .get(uuid)
                    .copied()
                    .filter(|count| *count > 0)
                    .map(|count| (uuid.clone(), sum / count as f64))
            })
            .collect::<HashMap<_, _>>()
    };
    HistoryPoint {
        telemetry_ranges: bucket.telemetry_ranges,
        timestamp,
        is_compacted: true,
        cpu_utilization: bucket.cpu_sum / samples,
        memory_utilization: bucket.memory_sum / samples,
        swap_utilization: bucket.swap_sum / samples,
        cpu_min: bucket.cpu_min.unwrap_or_default(),
        cpu_max: bucket.cpu_max.unwrap_or_default(),
        memory_min: bucket.memory_min.unwrap_or_default(),
        memory_max: bucket.memory_max.unwrap_or_default(),
        swap_min: bucket.swap_min.unwrap_or_default(),
        swap_max: bucket.swap_max.unwrap_or_default(),
        gpu_mins: bucket.gpu_mins,
        gpu_maxes: bucket.gpu_maxes,
        gpu_memory_mins: bucket.gpu_memory_mins,
        gpu_memory_maxes: bucket.gpu_memory_maxes,
        gpu_utilizations,
        gpu_memory_utilizations,
        gpu_temperatures_celsius: averages(
            &bucket.gpu_temperature_sums,
            &bucket.gpu_temperature_counts,
        ),
        gpu_power_watts: averages(&bucket.gpu_power_sums, &bucket.gpu_power_counts),
        gpu_fan_speeds_percent: averages(&bucket.gpu_fan_sums, &bucket.gpu_fan_counts)
            .into_iter()
            .map(|(uuid, value)| (uuid, Some(value)))
            .collect(),
        gpu_other_user_occupancies: HashMap::new(),
    }
}

fn gpu_other_user_occupancies(snapshot: &Snapshot) -> HashMap<String, bool> {
    if !snapshot.processes_sampled {
        return HashMap::new();
    }
    snapshot
        .gpus
        .iter()
        .map(|gpu| {
            let other_user_memory_mb = snapshot
                .processes
                .iter()
                .filter(|process| {
                    process.gpu_uuid == gpu.uuid
                        && !process.is_current_user
                        && is_attributable_gpu_process(&process.username, &process.command)
                })
                .map(|process| process.memory_used_mb.max(0.0))
                .sum::<f64>();
            let occupied = gpu.memory_total_mb > 0.0
                && other_user_memory_mb / gpu.memory_total_mb * 100.0 > 3.0;
            (gpu.uuid.clone(), occupied)
        })
        .collect()
}

fn backfill_gpu_occupancy_history(connection: &mut Connection) -> Result<(), String> {
    let rows = {
        let mut statement = connection.prepare(
            "SELECT id,payload_json FROM snapshots WHERE gpu_other_user_occupancy_json='{}' AND timestamp>=COALESCE((SELECT MAX(timestamp) FROM snapshots),0)-?1"
        ).map_err(|error| error.to_string())?;
        statement
            .query_map([RAW_HISTORY_SECONDS], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?
            .filter_map(Result::ok)
            .collect::<Vec<_>>()
    };
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    for (id, payload_json) in rows {
        let Ok(snapshot) = serde_json::from_str::<Snapshot>(&payload_json) else {
            continue;
        };
        let occupancy = gpu_other_user_occupancies(&snapshot);
        if occupancy.is_empty() {
            continue;
        }
        transaction
            .execute(
                "UPDATE snapshots SET gpu_other_user_occupancy_json=?2 WHERE id=?1",
                params![
                    id,
                    serde_json::to_string(&occupancy).map_err(|error| error.to_string())?
                ],
            )
            .map_err(|error| error.to_string())?;
    }
    transaction.commit().map_err(|error| error.to_string())
}

fn compact_time_bucket(
    connection: &Connection,
    server_id: &str,
    start: i64,
    end: i64,
) -> Result<(), String> {
    let mut bucket = TrendHistoryBucket::default();
    {
        let mut statement = connection.prepare("SELECT cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,payload_json FROM snapshots WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?3").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![server_id, start, end], |row| {
                Ok((
                    row.get::<_, f64>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (cpu, memory, swap, gpu_json, gpu_memory_json, payload_json) =
                row.map_err(|error| error.to_string())?;
            add_trend_sample(
                &mut bucket,
                cpu,
                memory,
                swap,
                &gpu_json,
                &gpu_memory_json,
                &payload_json,
            );
        }
    }
    if bucket.row_count > 0 {
        connection
            .execute(
                "DELETE FROM snapshots WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?3",
                params![server_id, start, end],
            )
            .map_err(|error| error.to_string())?;
        insert_compacted_trend(connection, server_id, start, &bucket)?;
    }
    Ok(())
}

fn compact_completed_tiers(
    connection: &Connection,
    server_id: &str,
    latest: i64,
) -> Result<(), String> {
    let long_end = bucket_start(latest - RAW_HISTORY_SECONDS, LONG_HISTORY_BUCKET_SECONDS);
    connection
        .execute(
            "DELETE FROM snapshots WHERE server_id=?1 AND timestamp<?2",
            params![server_id, latest - TREND_HISTORY_SECONDS],
        )
        .map_err(|error| error.to_string())?;
    // Catch every missed interval after sleep/disconnection, including singleton
    // raw snapshots. Already compacted buckets must not be rewritten each sample.
    let buckets = {
        let mut statement = connection.prepare(
            "SELECT DISTINCT timestamp - timestamp % ?3 FROM snapshots
             WHERE server_id=?1 AND timestamp<?2
             AND (timestamp % ?3 <> 0 OR COALESCE(json_extract(payload_json,'$.historyRangeVersion'),0) <> 1)"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                params![server_id, long_end, LONG_HISTORY_BUCKET_SECONDS],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    for start in buckets {
        compact_time_bucket(
            connection,
            server_id,
            start,
            start + LONG_HISTORY_BUCKET_SECONDS,
        )?;
    }
    Ok(())
}

fn retire_expired_legacy_trends(connection: &Connection, now: i64) -> Result<bool, String> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='history_trend_buckets')",
        [], |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    if !exists {
        return Ok(false);
    }
    // Keep any unexpired legacy rows: never discard unique historical data just
    // because its old schema is no longer queried. Drop indexes with the table.
    let removed = connection
        .execute(
            "DELETE FROM history_trend_buckets WHERE timestamp + bucket_seconds <= ?1",
            [now - TREND_HISTORY_SECONDS],
        )
        .map_err(|error| error.to_string())?;
    let remaining: i64 = connection
        .query_row("SELECT COUNT(*) FROM history_trend_buckets", [], |row| {
            row.get(0)
        })
        .map_err(|error| error.to_string())?;
    if remaining == 0 {
        connection
            .execute_batch("DROP TABLE history_trend_buckets;")
            .map_err(|error| error.to_string())?;
    }
    Ok(removed > 0 || remaining == 0)
}

/// Convert minute usage rows to additive hourly buckets. The old table remains
/// intact until every UI-facing aggregate has been verified in one transaction.
fn migrate_usage_to_hourly(connection: &mut Connection) -> Result<(), String> {
    let applied: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='usage-hourly-v1')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if applied {
        return Ok(());
    }
    let transaction = connection.transaction().map_err(|e| e.to_string())?;
    transaction.execute_batch(
        "CREATE TABLE usage_buckets_hourly (
            server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,gpu_uuid TEXT NOT NULL,username TEXT NOT NULL,
            active_seconds INTEGER NOT NULL,memory_mb_seconds REAL NOT NULL,coverage_seconds INTEGER NOT NULL,
            PRIMARY KEY(server_id,timestamp,gpu_uuid,username),
            FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS remote_usage_minutes (
            server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,
            PRIMARY KEY(server_id,timestamp),
            FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS remote_usage_hours (
            server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,
            PRIMARY KEY(server_id,timestamp),
            FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
         );
         INSERT OR IGNORE INTO remote_usage_minutes
         SELECT DISTINCT u.server_id,u.timestamp FROM usage_buckets u
         WHERE NOT EXISTS (SELECT 1 FROM local_usage_minutes l WHERE l.server_id=u.server_id AND l.timestamp=u.timestamp);
         INSERT INTO usage_buckets_hourly
         SELECT server_id,timestamp-timestamp%3600,gpu_uuid,username,
                SUM(active_seconds),SUM(memory_mb_seconds),SUM(coverage_seconds)
         FROM usage_buckets
         GROUP BY server_id,timestamp-timestamp%3600,gpu_uuid,username;"
    ).map_err(|e| e.to_string())?;

    let additive_mismatches: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM (
           SELECT old.server_id,old.hour,old.username FROM
             (SELECT server_id,timestamp-timestamp%3600 hour,username,SUM(active_seconds) active,SUM(memory_mb_seconds) memory FROM usage_buckets GROUP BY server_id,hour,username) old
           JOIN
             (SELECT server_id,timestamp hour,username,SUM(active_seconds) active,SUM(memory_mb_seconds) memory FROM usage_buckets_hourly GROUP BY server_id,hour,username) new
           ON new.server_id=old.server_id AND new.hour=old.hour AND new.username=old.username
           WHERE old.active<>new.active OR ABS(old.memory-new.memory)>0.000001
         )", [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    let coverage_mismatches: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM (
           SELECT old.server_id,old.hour,old.gpu_uuid FROM
             (SELECT server_id,hour,gpu_uuid,SUM(coverage) coverage FROM
                (SELECT server_id,timestamp-timestamp%3600 hour,timestamp,gpu_uuid,MAX(coverage_seconds) coverage FROM usage_buckets GROUP BY server_id,timestamp,gpu_uuid)
              GROUP BY server_id,hour,gpu_uuid) old
           JOIN
             (SELECT server_id,timestamp hour,gpu_uuid,MAX(coverage_seconds) coverage FROM usage_buckets_hourly GROUP BY server_id,timestamp,gpu_uuid) new
           ON new.server_id=old.server_id AND new.hour=old.hour AND new.gpu_uuid=old.gpu_uuid
           WHERE old.coverage<>new.coverage
         )", [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    let old_groups: i64 = transaction.query_row("SELECT COUNT(*) FROM (SELECT 1 FROM usage_buckets GROUP BY server_id,timestamp-timestamp%3600,gpu_uuid,username)", [], |row| row.get(0)).map_err(|e| e.to_string())?;
    let new_groups: i64 = transaction
        .query_row("SELECT COUNT(*) FROM usage_buckets_hourly", [], |row| {
            row.get(0)
        })
        .map_err(|e| e.to_string())?;
    if additive_mismatches != 0 || coverage_mismatches != 0 || old_groups != new_groups {
        return Err(format!(
            "小时用量迁移校验失败：累计差异 {additive_mismatches}，覆盖差异 {coverage_mismatches}，记录 {old_groups}/{new_groups}"
        ));
    }
    transaction
        .execute_batch(
            "DROP INDEX idx_usage_lookup;
         ALTER TABLE usage_buckets RENAME TO usage_buckets_minute_backup;
         ALTER TABLE usage_buckets_hourly RENAME TO usage_buckets;
         CREATE INDEX idx_usage_lookup ON usage_buckets(server_id,timestamp);
         DROP TABLE usage_buckets_minute_backup;
         INSERT INTO storage_migrations(key,applied_at) VALUES('usage-hourly-v1',unixepoch());",
        )
        .map_err(|e| e.to_string())?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(())
}

fn usage_migration_backup_path(path: &Path) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(".pre-usage-hourly-v1.backup");
    PathBuf::from(value)
}

fn sqlite_sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn remove_verified_migration_backup(path: &Path) -> Result<(), String> {
    for candidate in [path.to_path_buf(), sqlite_sidecar_path(path, "-wal"), sqlite_sidecar_path(path, "-shm")] {
        if candidate.exists() {
            std::fs::remove_file(&candidate).map_err(|error| format!("无法清理已验证的迁移备份 {}：{error}", candidate.display()))?;
        }
    }
    Ok(())
}

fn database_integrity_ok(connection: &Connection) -> bool {
    connection
        .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .map(|value| value == "ok")
        .unwrap_or(false)
}

fn compact_server_snapshot_history(
    connection: &Connection,
    server_id: &str,
    latest: i64,
) -> Result<usize, String> {
    let raw_cutoff = latest - RAW_HISTORY_SECONDS;
    let trend_cutoff = latest - TREND_HISTORY_SECONDS;
    let mut buckets: BTreeMap<i64, TrendHistoryBucket> = BTreeMap::new();
    {
        let mut statement = connection.prepare("SELECT timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,payload_json FROM snapshots WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?3 ORDER BY timestamp").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![server_id, trend_cutoff, raw_cutoff], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (timestamp, cpu, memory, swap, gpu_json, gpu_memory_json, payload_json) =
                row.map_err(|error| error.to_string())?;
            add_trend_sample(
                buckets
                    .entry(bucket_start(timestamp, LONG_HISTORY_BUCKET_SECONDS))
                    .or_default(),
                cpu,
                memory,
                swap,
                &gpu_json,
                &gpu_memory_json,
                &payload_json,
            );
        }
    }
    let removed = connection
        .execute(
            "DELETE FROM snapshots WHERE server_id=?1 AND timestamp<?2",
            params![server_id, raw_cutoff],
        )
        .map_err(|error| error.to_string())?;
    for (timestamp, bucket) in buckets {
        insert_compacted_trend(connection, server_id, timestamp, &bucket)?;
    }
    Ok(removed)
}

fn compact_existing_snapshot_history(connection: &mut Connection) -> Result<usize, String> {
    let servers = {
        let mut statement = connection
            .prepare("SELECT server_id,MAX(timestamp) FROM snapshots GROUP BY server_id")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    let mut removed = 0usize;
    for (server_id, latest) in servers {
        removed += compact_server_snapshot_history(&transaction, &server_id, latest)?;
    }
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(removed)
}

fn adjust_metric_totals(
    sums: &mut HashMap<String, f64>,
    counts: &mut HashMap<String, i64>,
    values: &HashMap<String, f64>,
    direction: i64,
) {
    for (uuid, value) in values {
        *sums.entry(uuid.clone()).or_default() += *value * direction as f64;
        *counts.entry(uuid.clone()).or_default() += direction;
        if counts.get(uuid).copied().unwrap_or_default() <= 0 {
            counts.remove(uuid);
            sums.remove(uuid);
        }
    }
}

fn update_hourly_history_bucket(
    connection: &Connection,
    server_id: &str,
    timestamp: i64,
    previous: Option<&StoredHistorySample>,
    next: &StoredHistorySample,
) -> Result<(), String> {
    update_hourly_history_bucket_weighted(connection, server_id, timestamp, previous, next, 1)
}

fn update_hourly_history_bucket_weighted(
    connection: &Connection,
    server_id: &str,
    timestamp: i64,
    previous: Option<&StoredHistorySample>,
    next: &StoredHistorySample,
    weight: i64,
) -> Result<(), String> {
    let bucket_timestamp = hour_start(timestamp);
    let mut bucket = connection.query_row(
        "SELECT sample_count,cpu_sum,memory_sum,gpu_utilization_sums_json,gpu_utilization_counts_json,gpu_memory_sums_json,gpu_memory_counts_json
         FROM history_hourly_buckets WHERE server_id=?1 AND timestamp=?2",
        params![server_id, bucket_timestamp],
        |row| {
            Ok(HourlyHistoryBucket {
                sample_count: row.get(0)?,
                cpu_sum: row.get(1)?,
                memory_sum: row.get(2)?,
                gpu_utilization_sums: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                gpu_utilization_counts: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
                gpu_memory_sums: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                gpu_memory_counts: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
            })
        },
    ).optional().map_err(|error| error.to_string())?.unwrap_or_default();

    if let Some(previous) = previous {
        bucket.cpu_sum -= previous.cpu_utilization * weight as f64;
        bucket.memory_sum -= previous.memory_utilization * weight as f64;
        adjust_metric_totals(
            &mut bucket.gpu_utilization_sums,
            &mut bucket.gpu_utilization_counts,
            &previous.gpu_utilizations,
            -weight,
        );
        adjust_metric_totals(
            &mut bucket.gpu_memory_sums,
            &mut bucket.gpu_memory_counts,
            &previous.gpu_memory_utilizations,
            -weight,
        );
    } else {
        bucket.sample_count += weight;
    }
    bucket.cpu_sum += next.cpu_utilization * weight as f64;
    bucket.memory_sum += next.memory_utilization * weight as f64;
    adjust_metric_totals(
        &mut bucket.gpu_utilization_sums,
        &mut bucket.gpu_utilization_counts,
        &next.gpu_utilizations,
        weight,
    );
    adjust_metric_totals(
        &mut bucket.gpu_memory_sums,
        &mut bucket.gpu_memory_counts,
        &next.gpu_memory_utilizations,
        weight,
    );

    connection.execute(
        "INSERT INTO history_hourly_buckets(server_id,timestamp,sample_count,cpu_sum,memory_sum,gpu_utilization_sums_json,gpu_utilization_counts_json,gpu_memory_sums_json,gpu_memory_counts_json)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(server_id,timestamp) DO UPDATE SET sample_count=excluded.sample_count,cpu_sum=excluded.cpu_sum,memory_sum=excluded.memory_sum,gpu_utilization_sums_json=excluded.gpu_utilization_sums_json,gpu_utilization_counts_json=excluded.gpu_utilization_counts_json,gpu_memory_sums_json=excluded.gpu_memory_sums_json,gpu_memory_counts_json=excluded.gpu_memory_counts_json",
        params![
            server_id,
            bucket_timestamp,
            bucket.sample_count,
            bucket.cpu_sum,
            bucket.memory_sum,
            serde_json::to_string(&bucket.gpu_utilization_sums).map_err(|error| error.to_string())?,
            serde_json::to_string(&bucket.gpu_utilization_counts).map_err(|error| error.to_string())?,
            serde_json::to_string(&bucket.gpu_memory_sums).map_err(|error| error.to_string())?,
            serde_json::to_string(&bucket.gpu_memory_counts).map_err(|error| error.to_string())?,
        ],
    ).map_err(|error| error.to_string())?;
    Ok(())
}

fn rebuild_hourly_history_buckets(connection: &mut Connection) -> Result<(), String> {
    let mut buckets: BTreeMap<(String, i64), HourlyHistoryBucket> = BTreeMap::new();
    {
        let mut statement = connection.prepare(
            "SELECT server_id,timestamp,cpu_utilization,memory_utilization,gpu_json,gpu_memory_json FROM snapshots ORDER BY server_id,timestamp"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (server_id, timestamp, cpu, memory, gpu_json, gpu_memory_json) =
                row.map_err(|error| error.to_string())?;
            let bucket = buckets
                .entry((server_id, hour_start(timestamp)))
                .or_default();
            bucket.sample_count += 1;
            bucket.cpu_sum += cpu;
            bucket.memory_sum += memory;
            adjust_metric_totals(
                &mut bucket.gpu_utilization_sums,
                &mut bucket.gpu_utilization_counts,
                &serde_json::from_str(&gpu_json).unwrap_or_default(),
                1,
            );
            adjust_metric_totals(
                &mut bucket.gpu_memory_sums,
                &mut bucket.gpu_memory_counts,
                &serde_json::from_str(&gpu_memory_json).unwrap_or_default(),
                1,
            );
        }
    }
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    transaction
        .execute("DELETE FROM history_hourly_buckets", [])
        .map_err(|error| error.to_string())?;
    for ((server_id, timestamp), bucket) in buckets {
        transaction.execute(
            "INSERT INTO history_hourly_buckets(server_id,timestamp,sample_count,cpu_sum,memory_sum,gpu_utilization_sums_json,gpu_utilization_counts_json,gpu_memory_sums_json,gpu_memory_counts_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![server_id, timestamp, bucket.sample_count, bucket.cpu_sum, bucket.memory_sum, serde_json::to_string(&bucket.gpu_utilization_sums).map_err(|error| error.to_string())?, serde_json::to_string(&bucket.gpu_utilization_counts).map_err(|error| error.to_string())?, serde_json::to_string(&bucket.gpu_memory_sums).map_err(|error| error.to_string())?, serde_json::to_string(&bucket.gpu_memory_counts).map_err(|error| error.to_string())?],
        ).map_err(|error| error.to_string())?;
    }
    transaction.commit().map_err(|error| error.to_string())
}

fn rebuild_server_hourly_history_buckets(
    connection: &Connection,
    server_id: &str,
) -> Result<(), String> {
    connection
        .execute(
            "DELETE FROM history_hourly_buckets WHERE server_id=?1",
            [server_id],
        )
        .map_err(|error| error.to_string())?;
    let samples = {
        let mut statement = connection
            .prepare("SELECT timestamp,cpu_utilization,memory_utilization,gpu_json,gpu_memory_json,payload_json FROM snapshots WHERE server_id=?1 ORDER BY timestamp")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([server_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    StoredHistorySample {
                        cpu_utilization: row.get(1)?,
                        memory_utilization: row.get(2)?,
                        gpu_utilizations: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                        gpu_memory_utilizations: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
                    },
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    for (timestamp, sample, payload_json) in samples {
        let payload: serde_json::Value = serde_json::from_str(&payload_json).unwrap_or_default();
        let is_compacted = payload
            .get("historyRangeVersion")
            .and_then(serde_json::Value::as_i64)
            == Some(1);
        let weight = if is_compacted {
            payload
                .get("sampleCount")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(1)
                .max(1)
        } else {
            1
        };
        update_hourly_history_bucket_weighted(connection, server_id, timestamp, None, &sample, weight)?;
    }
    Ok(())
}

fn collect_json_map_keys(value: &serde_json::Value, keys: &mut HashSet<String>) {
    if let Some(object) = value.as_object() {
        keys.extend(object.keys().cloned());
    }
}

fn row_foreign_gpu_uuids(
    gpu_json_columns: &[&str],
    payload_json: &str,
    foreign_gpu_uuids: &HashSet<String>,
) -> Vec<String> {
    let mut keys = HashSet::new();
    for column in gpu_json_columns {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(column) {
            collect_json_map_keys(&value, &mut keys);
        }
    }
    if let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_json) {
        if let Some(gpus) = payload.get("gpus").and_then(serde_json::Value::as_array) {
            keys.extend(gpus.iter().filter_map(|gpu| {
                gpu.get("uuid")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            }));
        }
        for field in [
            "gpuTemperatures",
            "gpuPower",
            "gpuFan",
            "gpuMins",
            "gpuMaxes",
            "gpuMemoryMins",
            "gpuMemoryMaxes",
            "gpuTemperatureMins",
            "gpuTemperatureMaxes",
            "gpuPowerMins",
            "gpuPowerMaxes",
            "gpuFanMins",
            "gpuFanMaxes",
        ] {
            if let Some(values) = payload.get(field) {
                collect_json_map_keys(values, &mut keys);
            }
        }
    }
    let mut matches: Vec<_> = keys
        .intersection(foreign_gpu_uuids)
        .cloned()
        .collect();
    matches.sort();
    matches
}

fn migrate_projects_to_detached_sources(connection: &mut Connection) -> Result<(), String> {
    let has_source_foreign_key = {
        let mut statement = connection
            .prepare("PRAGMA foreign_key_list(projects)")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |_| Ok(()))
            .map_err(|error| error.to_string())?;
        rows.filter_map(Result::ok).next().is_some()
    };
    if !has_source_foreign_key {
        return Ok(());
    }

    connection
        .execute_batch("PRAGMA foreign_keys=OFF;")
        .map_err(|error| error.to_string())?;
    let migration = connection.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE projects RENAME TO projects_with_source_fk;
         CREATE TABLE projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            source_server_id TEXT NOT NULL,
            source_path TEXT NOT NULL,
            source_exists INTEGER NOT NULL DEFAULT 0,
            source_is_directory INTEGER NOT NULL DEFAULT 0,
            source_size_bytes INTEGER NOT NULL DEFAULT 0,
            source_file_count INTEGER NOT NULL DEFAULT 0,
            source_modified_at INTEGER,
            dataset_ids_json TEXT NOT NULL DEFAULT '[]',
            model_ids_json TEXT NOT NULL DEFAULT '[]',
            targets_json TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            last_sync_at INTEGER,
            status TEXT NOT NULL DEFAULT 'unknown',
            last_error TEXT
         );
         INSERT INTO projects SELECT id,name,kind,source_server_id,source_path,source_exists,source_is_directory,source_size_bytes,source_file_count,source_modified_at,dataset_ids_json,'[]',targets_json,created_at,updated_at,last_sync_at,status,last_error FROM projects_with_source_fk;
         DROP TABLE projects_with_source_fk;
         CREATE INDEX idx_projects_updated ON projects(updated_at DESC);
         INSERT OR REPLACE INTO storage_migrations(key,applied_at) VALUES('projects-detached-source-v1',unixepoch());
         COMMIT;",
    );
    if let Err(error) = migration {
        let _ = connection.execute_batch("ROLLBACK; PRAGMA foreign_keys=ON;");
        return Err(error.to_string());
    }
    connection
        .execute_batch("PRAGMA foreign_keys=ON;")
        .map_err(|error| error.to_string())
}

fn recover_interrupted_project_syncs(connection: &Connection) -> Result<(), String> {
    let rows = {
        let mut statement = connection.prepare("SELECT id,targets_json FROM projects WHERE status='syncing' OR targets_json LIKE '%\"status\":\"syncing\"%'").map_err(|error| error.to_string())?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?
    };
    for (project_id, targets_json) in rows {
        let mut targets: Vec<ProjectTarget> = serde_json::from_str(&targets_json)
            .map_err(|error| format!("无法恢复项目 {project_id} 的同步状态：{error}"))?;
        let mut changed = false;
        for target in &mut targets {
            if target.status == "syncing" {
                target.status = "paused".into();
                target.error = Some("上次同步被中断，可继续同步".into());
                changed = true;
            }
        }
        if changed {
            connection.execute("UPDATE projects SET targets_json=?2,status='unknown',last_error=?3 WHERE id=?1", params![project_id, serde_json::to_string(&targets).map_err(|error| error.to_string())?, "上次同步被中断"]).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut connection = Connection::open(path).map_err(|error| error.to_string())?;
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA foreign_keys=ON;
                 CREATE TABLE IF NOT EXISTS servers (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    location TEXT,
                    host TEXT NOT NULL,
                    port INTEGER NOT NULL,
                    username TEXT NOT NULL,
                    ssh_alias TEXT,
                    identity_file TEXT,
                    proxy_jump TEXT,
                    tags_json TEXT NOT NULL DEFAULT '[]',
                    sampling_interval_seconds INTEGER NOT NULL DEFAULT 2,
                    history_retention_days INTEGER NOT NULL DEFAULT 90,
                    remote_history_enabled INTEGER NOT NULL DEFAULT 0,
                    remote_history_last_sync_at INTEGER,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    auth_method TEXT NOT NULL DEFAULT 'sshAgent',
                    status TEXT NOT NULL DEFAULT 'unknown',
                    last_error TEXT,
                    last_seen_at INTEGER,
                    credential_storage_state TEXT NOT NULL DEFAULT 'none'
                 );
                 CREATE TABLE IF NOT EXISTS snapshots (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    server_id TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    cpu_utilization REAL NOT NULL,
                    memory_utilization REAL NOT NULL,
                    swap_utilization REAL NOT NULL DEFAULT 0,
                    gpu_json TEXT NOT NULL,
                    gpu_memory_json TEXT NOT NULL DEFAULT '{}',
                    gpu_other_user_occupancy_json TEXT NOT NULL DEFAULT '{}',
                    payload_json TEXT NOT NULL,
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );
                 CREATE INDEX IF NOT EXISTS idx_snapshots_lookup ON snapshots(server_id, timestamp);
                 CREATE TABLE IF NOT EXISTS disk_scans (
                    server_id TEXT PRIMARY KEY,
                    payload_json TEXT NOT NULL,
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );
                 CREATE TABLE IF NOT EXISTS history_hourly_buckets (
                    server_id TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    sample_count INTEGER NOT NULL,
                    cpu_sum REAL NOT NULL,
                    memory_sum REAL NOT NULL,
                    gpu_utilization_sums_json TEXT NOT NULL DEFAULT '{}',
                    gpu_utilization_counts_json TEXT NOT NULL DEFAULT '{}',
                    gpu_memory_sums_json TEXT NOT NULL DEFAULT '{}',
                    gpu_memory_counts_json TEXT NOT NULL DEFAULT '{}',
                    PRIMARY KEY(server_id,timestamp),
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );
                 CREATE INDEX IF NOT EXISTS idx_history_hourly_lookup ON history_hourly_buckets(server_id,timestamp);
                 CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value_json TEXT NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS server_notification_settings (
                    server_id TEXT PRIMARY KEY,
                    mode TEXT NOT NULL DEFAULT 'all',
                    task INTEGER NOT NULL DEFAULT 1,
                    zombie INTEGER NOT NULL DEFAULT 1,
                    memory INTEGER NOT NULL DEFAULT 1,
                    system INTEGER NOT NULL DEFAULT 1,
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );
                 CREATE TABLE IF NOT EXISTS idle_reservations (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    filters_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER,
                    notify_mode TEXT NOT NULL,
                    status TEXT NOT NULL,
                    matched_gpu_keys_json TEXT NOT NULL DEFAULT '[]'
                 );
                 CREATE TABLE IF NOT EXISTS usage_buckets (
                    server_id TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    gpu_uuid TEXT NOT NULL,
                    username TEXT NOT NULL,
                    active_seconds INTEGER NOT NULL,
                    memory_mb_seconds REAL NOT NULL,
                    coverage_seconds INTEGER NOT NULL,
                    PRIMARY KEY(server_id,timestamp,gpu_uuid,username),
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );
                 CREATE TABLE IF NOT EXISTS projects (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    source_server_id TEXT NOT NULL,
                    source_path TEXT NOT NULL,
                    source_exists INTEGER NOT NULL DEFAULT 0,
                    source_is_directory INTEGER NOT NULL DEFAULT 0,
                    source_size_bytes INTEGER NOT NULL DEFAULT 0,
                    source_file_count INTEGER NOT NULL DEFAULT 0,
                    source_modified_at INTEGER,
                    dataset_ids_json TEXT NOT NULL DEFAULT '[]',
                    model_ids_json TEXT NOT NULL DEFAULT '[]',
                    targets_json TEXT NOT NULL DEFAULT '[]',
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    last_sync_at INTEGER,
                    status TEXT NOT NULL DEFAULT 'unknown',
                    last_error TEXT
                 );
                 CREATE INDEX IF NOT EXISTS idx_projects_updated ON projects(updated_at DESC);
                 CREATE INDEX IF NOT EXISTS idx_usage_lookup ON usage_buckets(server_id,timestamp);",
            )
            .map_err(|error| error.to_string())?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS remote_cleanup_queue (
                server_id TEXT PRIMARY KEY,
                server_json TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                last_error TEXT,
                managed_public_key TEXT
             );",
            )
            .map_err(|error| error.to_string())?;
        connection.execute_batch("CREATE TABLE IF NOT EXISTS credential_reclaim_queue (id TEXT PRIMARY KEY, payload_json TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()));").map_err(|error| error.to_string())?;
        let cleanup_columns = {
            let mut statement = connection
                .prepare("PRAGMA table_info(remote_cleanup_queue)")
                .map_err(|error| error.to_string())?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| error.to_string())?;
            columns.filter_map(Result::ok).collect::<HashSet<_>>()
        };
        if !cleanup_columns.contains("managed_public_key") {
            connection
                .execute(
                    "ALTER TABLE remote_cleanup_queue ADD COLUMN managed_public_key TEXT",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        connection.execute_batch("CREATE TABLE IF NOT EXISTS storage_migrations (key TEXT PRIMARY KEY, applied_at INTEGER NOT NULL);").map_err(|error| error.to_string())?;
        let retention_migration_applied: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='server-history-retention-90d-v1')", [], |row| row.get(0)).map_err(|error| error.to_string())?;
        if !retention_migration_applied {
            connection
                .execute(
                    "UPDATE servers SET history_retention_days=90 WHERE history_retention_days=30",
                    [],
                )
                .map_err(|error| error.to_string())?;
            connection.execute("INSERT INTO storage_migrations(key,applied_at) VALUES('server-history-retention-90d-v1',unixepoch())", []).map_err(|error| error.to_string())?;
        }
        let snapshot_columns = {
            let mut statement = connection
                .prepare("PRAGMA table_info(snapshots)")
                .map_err(|error| error.to_string())?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| error.to_string())?;
            columns.filter_map(Result::ok).collect::<HashSet<_>>()
        };
        if !snapshot_columns.contains("gpu_memory_json") {
            connection
                .execute(
                    "ALTER TABLE snapshots ADD COLUMN gpu_memory_json TEXT NOT NULL DEFAULT '{}'",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !snapshot_columns.contains("swap_utilization") {
            connection
                .execute(
                    "ALTER TABLE snapshots ADD COLUMN swap_utilization REAL NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !snapshot_columns.contains("gpu_other_user_occupancy_json") {
            connection.execute("ALTER TABLE snapshots ADD COLUMN gpu_other_user_occupancy_json TEXT NOT NULL DEFAULT '{}'", []).map_err(|error| error.to_string())?;
            backfill_gpu_occupancy_history(&mut connection)?;
        }
        let server_columns = {
            let mut statement = connection
                .prepare("PRAGMA table_info(servers)")
                .map_err(|error| error.to_string())?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| error.to_string())?;
            columns.filter_map(Result::ok).collect::<HashSet<_>>()
        };
        if !server_columns.contains("ssh_hops_json") {
            connection.execute("ALTER TABLE servers ADD COLUMN ssh_hops_json TEXT NOT NULL DEFAULT '[]'", []).map_err(|e| e.to_string())?;
        }
        if !server_columns.contains("ssh_route_revision") {
            connection.execute("ALTER TABLE servers ADD COLUMN ssh_route_revision INTEGER NOT NULL DEFAULT 0", []).map_err(|e| e.to_string())?;
        }
        if !server_columns.contains("ssh_hops_valid") {
            connection.execute("ALTER TABLE servers ADD COLUMN ssh_hops_valid INTEGER NOT NULL DEFAULT 1", []).map_err(|e| e.to_string())?;
        }
        let route_guard_applied: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='legacy-route-guard-v1')", [], |row| row.get(0)).map_err(|e| e.to_string())?;
        if !route_guard_applied {
            // Earlier development builds had no trigger. Imports from those
            // builds stored a concrete chain in proxy_jump, so a mismatch on
            // first upgrade is evidence of a later legacy edit. Retain the raw
            // metadata, but give the edited legacy route precedence.
            let transaction = connection.transaction().map_err(|e| e.to_string())?;
            let mut query = transaction.prepare("SELECT id,proxy_jump,ssh_hops_json FROM servers WHERE ssh_hops_json<>'[]'").map_err(|e| e.to_string())?;
            let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, String>(2)?))).map_err(|e| e.to_string())?;
            let mut stale = Vec::new();
            for row in rows {
                let (id, proxy, json) = row.map_err(|e| e.to_string())?;
                let hops: Vec<SshHop> = serde_json::from_str(&json).map_err(|e| e.to_string())?;
                if !hops.is_empty() && proxy.as_deref().map(str::trim) != crate::ssh_routes::concrete_chain(&hops).as_deref() {
                    stale.push(id);
                }
            }
            drop(query);
            for id in stale {
                transaction.execute("UPDATE servers SET ssh_hops_valid=0 WHERE id=?1", [id]).map_err(|e| e.to_string())?;
            }
            transaction.execute("INSERT INTO storage_migrations(key,applied_at) VALUES('legacy-route-guard-v1',unixepoch())", []).map_err(|e| e.to_string())?;
            transaction.commit().map_err(|e| e.to_string())?;
        }
        // Old binaries update only legacy columns. Keep the saved hop metadata
        // for credential ownership, but never let it override a later old edit.
        connection.execute_batch("CREATE TRIGGER IF NOT EXISTS invalidate_legacy_ssh_route
            AFTER UPDATE OF host,port,username,ssh_alias,proxy_jump,auth_method,identity_file ON servers
            WHEN NEW.ssh_route_revision = OLD.ssh_route_revision AND
                 (NEW.host IS NOT OLD.host OR NEW.port IS NOT OLD.port OR NEW.username IS NOT OLD.username
                  OR NEW.ssh_alias IS NOT OLD.ssh_alias OR NEW.proxy_jump IS NOT OLD.proxy_jump
                  OR NEW.auth_method IS NOT OLD.auth_method OR NEW.identity_file IS NOT OLD.identity_file)
            BEGIN UPDATE servers SET ssh_hops_valid=0 WHERE id=NEW.id; END;").map_err(|e| e.to_string())?;
        if !server_columns.contains("location") {
            connection
                .execute("ALTER TABLE servers ADD COLUMN location TEXT", [])
                .map_err(|error| error.to_string())?;
        }
        if !server_columns.contains("remote_history_enabled") {
            connection.execute("ALTER TABLE servers ADD COLUMN remote_history_enabled INTEGER NOT NULL DEFAULT 0", []).map_err(|error| error.to_string())?;
        }
        if !server_columns.contains("remote_history_last_sync_at") {
            connection
                .execute(
                    "ALTER TABLE servers ADD COLUMN remote_history_last_sync_at INTEGER",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !server_columns.contains("sort_order") {
            connection
                .execute(
                    "ALTER TABLE servers ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !server_columns.contains("credential_storage_state") {
            connection.execute("ALTER TABLE servers ADD COLUMN credential_storage_state TEXT NOT NULL DEFAULT 'none'", []).map_err(|error| error.to_string())?;
            connection.execute("UPDATE servers SET credential_storage_state='enabled' WHERE auth_method='password'", []).map_err(|error| error.to_string())?;
        }
        let reservation_columns = {
            let mut statement = connection
                .prepare("PRAGMA table_info(idle_reservations)")
                .map_err(|error| error.to_string())?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| error.to_string())?;
            columns.filter_map(Result::ok).collect::<HashSet<_>>()
        };
        if !reservation_columns.contains("current_available_gpu_keys_json") {
            connection.execute("ALTER TABLE idle_reservations ADD COLUMN current_available_gpu_keys_json TEXT NOT NULL DEFAULT '[]'", []).map_err(|error| error.to_string())?;
        }
        if !reservation_columns.contains("pending_confirmation_gpu_keys_json") {
            connection.execute("ALTER TABLE idle_reservations ADD COLUMN pending_confirmation_gpu_keys_json TEXT NOT NULL DEFAULT '[]'", []).map_err(|error| error.to_string())?;
        }
        let project_columns = {
            let mut statement = connection
                .prepare("PRAGMA table_info(projects)")
                .map_err(|error| error.to_string())?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| error.to_string())?;
            columns.filter_map(Result::ok).collect::<HashSet<_>>()
        };
        if !project_columns.contains("dataset_ids_json") {
            connection
                .execute(
                    "ALTER TABLE projects ADD COLUMN dataset_ids_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !project_columns.contains("model_ids_json") {
            connection
                .execute(
                    "ALTER TABLE projects ADD COLUMN model_ids_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        if !project_columns.contains("source_modified_at") {
            connection
                .execute(
                    "ALTER TABLE projects ADD COLUMN source_modified_at INTEGER",
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        migrate_projects_to_detached_sources(&mut connection)?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS local_usage_minutes (
                server_id TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                PRIMARY KEY(server_id,timestamp),
                FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
             );",
            )
            .map_err(|error| error.to_string())?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS remote_usage_minutes(server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,PRIMARY KEY(server_id,timestamp),FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE);
             CREATE TABLE IF NOT EXISTS remote_usage_hours(server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,PRIMARY KEY(server_id,timestamp),FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE);"
        ).map_err(|error| error.to_string())?;
        connection.execute(
            "DELETE FROM snapshots WHERE id NOT IN (SELECT MAX(id) FROM snapshots GROUP BY server_id,timestamp)",
            [],
        ).map_err(|error| error.to_string())?;
        connection.execute("CREATE UNIQUE INDEX IF NOT EXISTS idx_snapshots_unique ON snapshots(server_id,timestamp)", []).map_err(|error| error.to_string())?;
        let hourly_bucket_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM history_hourly_buckets", [], |row| {
                row.get(0)
            })
            .map_err(|error| error.to_string())?;
        let snapshot_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM snapshots", [], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        if hourly_bucket_count == 0 && snapshot_count > 0 {
            rebuild_hourly_history_buckets(&mut connection)?;
        }
        let tier_migration_applied: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='snapshot-tier-v2')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if !tier_migration_applied && snapshot_count > 0 {
            let removed_snapshots = compact_existing_snapshot_history(&mut connection)?;
            connection.execute("INSERT INTO storage_migrations(key,applied_at) VALUES('snapshot-tier-v2',unixepoch())", []).map_err(|error| error.to_string())?;
            if removed_snapshots > 0 {
                connection
                    .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
                    .map_err(|error| error.to_string())?;
            }
        }
        let repair_applied: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='snapshot-tier-gap-repair-v1')", [], |row| row.get(0)).map_err(|error| error.to_string())?;
        if !repair_applied {
            compact_existing_snapshot_history(&mut connection)?;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        let retired_legacy = {
            let transaction = connection
                .transaction()
                .map_err(|error| error.to_string())?;
            let retired = retire_expired_legacy_trends(&transaction, now)?;
            transaction.commit().map_err(|error| error.to_string())?;
            retired
        };
        // Do not run VACUUM before the first window is shown. Rewriting a large
        // database can take seconds or minutes; the app schedules this work in
        // the background after startup and retries on the next launch if busy.
        let _ = (repair_applied, retired_legacy);
        recover_interrupted_project_syncs(&connection)?;
        // A process restart must not leave persisted scans permanently running.
        let interrupted = {
            let mut query = connection.prepare("SELECT payload_json FROM disk_scans").map_err(|error| error.to_string())?;
            let rows = query.query_map([], |row| row.get::<_, String>(0)).map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?
        };
        for payload in interrupted {
            let mut state: DiskScanState = serde_json::from_str(&payload).map_err(|error| error.to_string())?;
            if state.running || state.queued {
                state.finish(MountScanStatus::ConnectionFailed, crate::disk_scan::now());
                connection.execute("UPDATE disk_scans SET payload_json=?2 WHERE server_id=?1", params![state.server_id, serde_json::to_string(&state).map_err(|error| error.to_string())?]).map_err(|error| error.to_string())?;
            }
        }
        let database = Self {
            connection: Mutex::new(connection),
            session_passwords: Mutex::new(HashMap::new()),
            credential_errors: Mutex::new(HashMap::new()),
            path: path.to_path_buf(),
            maintenance: AtomicBool::new(false),
        };
        database.retry_credential_reclaims();
        Ok(database)
    }

    pub fn set_maintenance(&self, value: bool) { self.maintenance.store(value, Ordering::Release); }
    pub fn is_maintenance(&self) -> bool { self.maintenance.load(Ordering::Acquire) }

    /// Perform the potentially expensive usage migration only after the first
    /// window is visible. A separate connection keeps normal WAL reads usable.
    pub fn migrate_usage_in_background(path: &Path) -> Result<(), String> {
        let mut connection = Connection::open(path).map_err(|error| error.to_string())?;
        connection
            .execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
            .map_err(|error| error.to_string())?;
        let applied: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='usage-hourly-v1')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let backup_path = usage_migration_backup_path(path);
        let usage_rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM usage_buckets", [], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        if !applied && usage_rows > 0 {
            if !backup_path.exists() {
                connection
                    .backup(MAIN_DB, &backup_path, None)
                    .map_err(|error| format!("无法备份迁移前的用量数据库：{error}"))?;
            }
            let backup = Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|error| format!("无法验证用量数据库备份：{error}"))?;
            if !database_integrity_ok(&backup) {
                return Err("迁移前的用量数据库备份完整性校验失败".into());
            }
        }
        migrate_usage_to_hourly(&mut connection)?;
        prepare_usage_reconciliation(&connection)?;
        if !applied && !database_integrity_ok(&connection) {
            return Err("小时用量迁移后的数据库完整性校验失败，迁移前备份已保留".into());
        }
        if applied && backup_path.exists() && database_integrity_ok(&connection) {
            let backup = Connection::open_with_flags(&backup_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|error| format!("无法验证待清理的迁移备份：{error}"))?;
            if database_integrity_ok(&backup) {
                drop(backup);
                remove_verified_migration_backup(&backup_path)?;
            }
        }
        Ok(())
    }

    /// Reclaim pages deleted by migrations after the UI is already available.
    /// This is intentionally best-effort; a locked database is retried later.
    pub fn reclaim_storage_space(&self) -> Result<(), String> {
        // VACUUM must not hold the shared connection mutex while other commands read.
        let connection = Connection::open(&self.path).map_err(|error| error.to_string())?;
        connection.busy_timeout(std::time::Duration::ZERO).map_err(|error| error.to_string())?;
        let repair_applied: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM storage_migrations WHERE key='snapshot-tier-gap-repair-v1')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let freelist_bytes: i64 = connection
            .query_row("PRAGMA freelist_count", [], |row| row.get::<_, i64>(0))
            .map_err(|error| error.to_string())?
            * connection
                .query_row("PRAGMA page_size", [], |row| row.get::<_, i64>(0))
                .map_err(|error| error.to_string())?;
        if repair_applied && freelist_bytes < 32 * 1024 * 1024 {
            return Ok(());
        }
        connection
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|error| error.to_string())?;
        connection
            .execute(
                "INSERT OR IGNORE INTO storage_migrations(key,applied_at) VALUES('snapshot-tier-gap-repair-v1',unixepoch())",
                [],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn storage_size_bytes(&self) -> u64 {
        let sidecar = |suffix: &str| {
            let mut value = self.path.as_os_str().to_os_string();
            value.push(suffix);
            PathBuf::from(value)
        };
        let wal_path = sidecar("-wal");
        let shm_path = sidecar("-shm");
        [&self.path, &wal_path, &shm_path]
            .into_iter()
            .filter_map(|path| std::fs::metadata(path).ok())
            .map(|metadata| metadata.len())
            .sum()
    }

    pub fn list_servers(&self) -> Result<Vec<Server>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection
            .prepare("SELECT id,name,location,host,port,username,ssh_alias,identity_file,proxy_jump,tags_json,sampling_interval_seconds,history_retention_days,remote_history_enabled,remote_history_last_sync_at,auth_method,status,last_error,last_seen_at,sort_order,CASE WHEN ssh_hops_valid=1 THEN ssh_hops_json ELSE '[]' END FROM servers ORDER BY sort_order,name COLLATE NOCASE")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let tags: String = row.get(9)?;
                Ok(Server {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    location: row.get(2)?,
                    host: row.get(3)?,
                    port: row.get(4)?,
                    username: row.get(5)?,
                    ssh_alias: row.get(6)?,
                    identity_file: row.get(7)?,
                    proxy_jump: row.get(8)?, ssh_hops: serde_json::from_str(&row.get::<_, String>(19)?).map_err(|e| rusqlite::Error::FromSqlConversionFailure(19, rusqlite::types::Type::Text, Box::new(e)))?,
                    tags: serde_json::from_str(&tags).unwrap_or_default(),
                    sampling_interval_seconds: row.get(10)?,
                    history_retention_days: row.get(11)?,
                    remote_history_enabled: row.get(12)?,
                    remote_history_last_sync_at: row.get(13)?,
                    auth_method: row.get(14)?,
                    status: row.get(15)?,
                    last_error: row.get(16)?,
                    last_seen_at: row.get(17)?,
                    sort_order: row.get(18)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn get_server(&self, id: &str) -> Result<Server, String> {
        self.list_servers()?
            .into_iter()
            .find(|server| server.id == id)
            .ok_or_else(|| format!("找不到服务器 {id}"))
    }

    pub fn list_server_notification_settings(
        &self,
    ) -> Result<Vec<ServerNotificationSettings>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare(
            "SELECT servers.id,COALESCE(settings.mode,'all'),COALESCE(settings.task,1),COALESCE(settings.zombie,1),COALESCE(settings.memory,1),COALESCE(settings.system,1)
             FROM servers LEFT JOIN server_notification_settings settings ON settings.server_id=servers.id ORDER BY servers.sort_order"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(ServerNotificationSettings {
                    server_id: row.get(0)?,
                    mode: row.get(1)?,
                    task: row.get(2)?,
                    zombie: row.get(3)?,
                    memory: row.get(4)?,
                    system: row.get(5)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn save_server_notification_settings(
        &self,
        mut settings: ServerNotificationSettings,
    ) -> Result<ServerNotificationSettings, String> {
        if !matches!(settings.mode.as_str(), "all" | "off" | "partial") {
            return Err("未知的服务器通知模式".into());
        }
        let enabled_count = [
            settings.task,
            settings.zombie,
            settings.memory,
            settings.system,
        ]
        .into_iter()
        .filter(|enabled| *enabled)
        .count();
        if settings.mode == "off" {
            settings.task = false;
            settings.zombie = false;
            settings.memory = false;
            settings.system = false;
        } else if settings.mode == "all" || enabled_count == 4 {
            settings.mode = "all".into();
            settings.task = true;
            settings.zombie = true;
            settings.memory = true;
            settings.system = true;
        } else if enabled_count == 0 {
            return Err("部分通知至少保留一项".into());
        }
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM servers WHERE id=?1)",
                [&settings.server_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if !exists {
            return Err(format!("找不到服务器 {}", settings.server_id));
        }
        connection.execute(
            "INSERT INTO server_notification_settings(server_id,mode,task,zombie,memory,system) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(server_id) DO UPDATE SET mode=excluded.mode,task=excluded.task,zombie=excluded.zombie,memory=excluded.memory,system=excluded.system",
            params![settings.server_id, settings.mode, settings.task, settings.zombie, settings.memory, settings.system],
        ).map_err(|error| error.to_string())?;
        Ok(settings)
    }

    pub fn save_server(&self, mut draft: ServerDraft) -> Result<Server, String> {
        self.retry_credential_reclaims();
        if let Some(id) = draft.id.as_deref() {
            let old_key = self.connection.lock().map_err(|e| e.to_string())?
                .query_row("SELECT identity_file FROM servers WHERE id=?1", [id], |row| row.get::<_, Option<String>>(0))
                .optional().map_err(|e| e.to_string())?.flatten();
            let old_hops = self.connection.lock().map_err(|e| e.to_string())?
                .query_row("SELECT ssh_hops_json FROM servers WHERE id=?1", [id], |row| row.get::<_, String>(0))
                .optional().map_err(|e| e.to_string())?.map(|s| serde_json::from_str::<Vec<SshHop>>(&s)).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
            self.enqueue_credential_reclaim(old_key.into_iter().collect(), old_hops)?;
            let saved = self.save_server_inner(draft)?;
            self.retry_credential_reclaims();
            return Ok(saved);
        }
        if draft.auth_method == "password" && draft.password.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return Err("使用密码认证时必须输入 SSH 密码".into());
        }
        let id = Uuid::new_v4().to_string();
        draft.id = Some(id.clone());
        match self.save_server_inner(draft) {
            Ok(server) => Ok(server),
            Err(error) => {
                // Credential persistence may fail after the new row was inserted.
                self.delete_server_record(&id, true)
                    .map_err(|cleanup| format!("{error}；撤销新记录失败：{cleanup}"))?;
                Err(error)
            }
        }
    }

    fn enqueue_credential_reclaim(&self, identity_files: Vec<String>, hops: Vec<SshHop>) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        Self::queue_credential_reclaim(&connection, identity_files, hops)
    }

    fn queue_credential_reclaim(connection: &Connection, identity_files: Vec<String>, hops: Vec<SshHop>) -> Result<(), String> {
        let mut identity_files = identity_files;
        identity_files.extend(hops.iter().filter_map(|hop| hop.identity_file.clone()));
        identity_files.sort();
        identity_files.dedup();
        if identity_files.is_empty() && hops.iter().all(|hop| hop.credential_id.is_none()) { return Ok(()); }
        let payload = serde_json::to_string(&CredentialReclaimTask { identity_files, hops }).map_err(|e| e.to_string())?;
        connection.execute("INSERT INTO credential_reclaim_queue(id,payload_json) VALUES(?1,?2)", params![Uuid::new_v4().to_string(), payload]).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn retry_credential_reclaims(&self) {
        let tasks = (|| -> Result<Vec<(String, CredentialReclaimTask)>, String> {
            let connection = self.connection.lock().map_err(|e| e.to_string())?;
            let mut statement = connection.prepare("SELECT id,payload_json FROM credential_reclaim_queue ORDER BY created_at").map_err(|e| e.to_string())?;
            let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
            rows.map(|row| {
                let (id, json) = row.map_err(|e| e.to_string())?;
                Ok((id, serde_json::from_str(&json).map_err(|e| e.to_string())?))
            }).collect()
        })();
        let Ok(tasks) = tasks else { return; };
        for (id, task) in tasks {
            let result = (|| -> Result<(), String> {
                for path in &task.identity_files { self.reclaim_imported_key(Some(path))?; }
                self.reclaim_hops(&task.hops)?;
                Ok(())
            })();
            if result.is_ok() {
                if let Ok(connection) = self.connection.lock() {
                    let _ = connection.execute("DELETE FROM credential_reclaim_queue WHERE id=?1", [id]);
                }
            } else {
                eprintln!("旧私钥或跳板凭证暂未回收；数据库操作已完成，将在下次操作或启动时重试。");
            }
        }
    }

    fn save_server_inner(&self, draft: ServerDraft) -> Result<Server, String> {
        crate::ssh_routes::validate(&draft.ssh_hops)?;
        if draft.host.trim().is_empty() || draft.username.trim().is_empty() {
            return Err("主机地址和用户名不能为空".into());
        }
        if !draft.name.trim().is_empty() && draft.name.trim().chars().count() > 24 {
            return Err("服务器名称不能超过 24 个字符".into());
        }
        if draft.auth_method == "password"
            && draft.id.is_none()
            && draft
                .password
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
        {
            return Err("使用密码认证时必须输入 SSH 密码".into());
        }
        if draft.port == 0 {
            return Err("SSH 端口必须在 1–65535 之间".into());
        }
        let id = draft
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let name = if draft.name.trim().is_empty() {
            draft.host.trim().to_string()
        } else {
            draft.name.trim().to_string()
        };
        let tags = serde_json::to_string(&draft.tags).map_err(|error| error.to_string())?;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let duplicate_name = connection.query_row(
            "SELECT name FROM servers WHERE lower(trim(host))=lower(trim(?1)) AND port=?2 AND trim(username)=trim(?3) AND id<>?4 LIMIT 1",
            params![draft.host, draft.port, draft.username, id],
            |row| row.get::<_, String>(0),
        ).optional().map_err(|error| error.to_string())?;
        if let Some(existing_name) = duplicate_name {
            return Err(format!(
                "服务器已存在：{existing_name}（{}@{}:{}）",
                draft.username.trim(),
                draft.host.trim(),
                draft.port
            ));
        }
        connection.execute(
            "INSERT INTO servers (id,name,location,host,port,username,ssh_alias,identity_file,proxy_jump,tags_json,sampling_interval_seconds,history_retention_days,remote_history_enabled,auth_method,status,sort_order,ssh_hops_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,'unknown',COALESCE((SELECT MAX(sort_order)+1 FROM servers),0),?15)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,location=excluded.location,host=excluded.host,port=excluded.port,username=excluded.username,ssh_alias=excluded.ssh_alias,identity_file=excluded.identity_file,proxy_jump=excluded.proxy_jump,tags_json=excluded.tags_json,sampling_interval_seconds=excluded.sampling_interval_seconds,history_retention_days=excluded.history_retention_days,remote_history_enabled=excluded.remote_history_enabled,auth_method=excluded.auth_method,ssh_hops_json=excluded.ssh_hops_json,ssh_route_revision=servers.ssh_route_revision+1,ssh_hops_valid=1",
            params![id, name, blank_to_none(draft.location), draft.host.trim(), draft.port, draft.username.trim(), blank_to_none(draft.ssh_alias), blank_to_none(draft.identity_file), blank_to_none(draft.proxy_jump), tags, draft.sampling_interval_seconds.max(2), draft.history_retention_days.max(1), draft.remote_history_enabled, draft.auth_method, serde_json::to_string(&draft.ssh_hops).map_err(|e| e.to_string())?],
        ).map_err(|error| error.to_string())?;
        drop(connection);

        if draft.auth_method == "password" {
            if let Some(password) = draft.password.filter(|value| !value.is_empty()) {
                self.session_passwords
                    .lock()
                    .map_err(|error| error.to_string())?
                    .insert(id.clone(), password.clone());
                self.credential_errors
                    .lock()
                    .map_err(|error| error.to_string())?
                    .remove(&id);
                if draft.save_password {
                    let entry = keyring::Entry::new("com.racktop.desktop", &id)
                        .map_err(|error| error.to_string())?;
                    entry
                        .set_password(&password)
                        .map_err(|error| format!("无法写入系统安全凭据存储：{error}"))?;
                    self.set_credential_storage_state(&id, "enabled")?;
                } else {
                    self.set_credential_storage_state(&id, "none")?;
                }
            }
        } else {
            self.session_passwords
                .lock()
                .map_err(|error| error.to_string())?
                .remove(&id);
            self.credential_errors
                .lock()
                .map_err(|error| error.to_string())?
                .remove(&id);
            self.set_credential_storage_state(&id, "none")?;
        }
        self.get_server(&id)
    }

    pub fn reorder_servers(&self, server_ids: &[String]) -> Result<(), String> {
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        for (index, id) in server_ids.iter().enumerate() {
            transaction
                .execute(
                    "UPDATE servers SET sort_order=?2 WHERE id=?1",
                    params![id, index as i64],
                )
                .map_err(|error| error.to_string())?;
        }
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn delete_server(&self, id: &str) -> Result<(), String> {
        self.delete_server_record(id, true)
    }

    pub fn delete_server_record(&self, id: &str, delete_credential: bool) -> Result<(), String> {
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let imported_key = connection.query_row("SELECT identity_file FROM servers WHERE id=?1", [id], |row| row.get::<_, Option<String>>(0))
            .optional().map_err(|error| error.to_string())?.flatten();
        let old_hops = connection.query_row("SELECT ssh_hops_json FROM servers WHERE id=?1", [id], |row| row.get::<_, String>(0))
            .optional().map_err(|e| e.to_string())?.map(|s| serde_json::from_str::<Vec<SshHop>>(&s)).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
        let auth_method = connection
            .query_row("SELECT auth_method FROM servers WHERE id=?1", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let projects = {
            let mut statement = transaction
                .prepare("SELECT id,source_server_id,targets_json FROM projects")
                .map_err(|error| error.to_string())?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };
        for (project_id, source_server_id, targets_json) in projects {
            let mut targets: Vec<ProjectTarget> = serde_json::from_str(&targets_json)
                .map_err(|error| format!("无法读取项目 {project_id} 的目标服务器配置：{error}"))?;
            let previous_target_count = targets.len();
            targets.retain(|target| target.server_id != id);
            let removed_target = targets.len() != previous_target_count;
            let removed_source = source_server_id == id;
            if removed_target || removed_source {
                transaction.execute(
                    "UPDATE projects SET targets_json=?2,source_exists=CASE WHEN ?3 THEN 0 ELSE source_exists END,status=CASE WHEN ?3 THEN 'error' ELSE 'unknown' END,last_error=CASE WHEN ?3 THEN '主服务器已移除' ELSE NULL END,updated_at=unixepoch() WHERE id=?1",
                    params![project_id, serde_json::to_string(&targets).map_err(|error| error.to_string())?, removed_source],
                ).map_err(|error| error.to_string())?;
            }
        }
        Self::queue_credential_reclaim(&transaction, imported_key.into_iter().collect(), old_hops)?;
        transaction
            .execute("DELETE FROM servers WHERE id=?1", [id])
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        drop(connection);
        if delete_credential && auth_method.as_deref() == Some("password") {
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", id) {
                let _ = entry.delete_credential();
            }
        }
        if delete_credential {
            if let Ok(mut passwords) = self.session_passwords.lock() { passwords.remove(id); }
            if let Ok(mut errors) = self.credential_errors.lock() { errors.remove(id); }
        }
        self.retry_credential_reclaims();
        Ok(())
    }

    pub fn enqueue_remote_cleanup(
        &self,
        server: &Server,
        now: i64,
        error: &str,
        managed_public_key: Option<&str>,
    ) -> Result<(), String> {
        let server_json = serde_json::to_string(server).map_err(|error| error.to_string())?;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.execute(
            "INSERT INTO remote_cleanup_queue (server_id,server_json,created_at,expires_at,last_error,managed_public_key) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(server_id) DO UPDATE SET server_json=excluded.server_json,expires_at=excluded.expires_at,last_error=excluded.last_error,managed_public_key=excluded.managed_public_key",
            params![server.id, server_json, now, now + REMOTE_CLEANUP_TTL_SECONDS, error, managed_public_key],
        ).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn list_remote_cleanup_tasks(&self) -> Result<Vec<RemoteCleanupTask>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare("SELECT server_json,expires_at,last_error,managed_public_key FROM remote_cleanup_queue ORDER BY created_at").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let server_json: String = row.get(0)?;
                Ok(RemoteCleanupTask {
                    server: serde_json::from_str(&server_json).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?,
                    expires_at: row.get(1)?,
                    managed_public_key: row.get(3)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn update_remote_cleanup_error(&self, server_id: &str, error: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection
            .execute(
                "UPDATE remote_cleanup_queue SET last_error=?2 WHERE server_id=?1",
                params![server_id, error],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn finish_remote_cleanup(
        &self,
        server_id: &str,
        delete_credential: bool,
    ) -> Result<(), String> {
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection.transaction().map_err(|error| error.to_string())?;
        let old_server = transaction.query_row("SELECT server_json FROM remote_cleanup_queue WHERE server_id=?1", [server_id], |row| row.get::<_, String>(0))
            .optional().map_err(|error| error.to_string())?
            .map(|json| serde_json::from_str::<Server>(&json)).transpose().map_err(|error| error.to_string())?;
        if let Some(server) = old_server {
            Self::queue_credential_reclaim(&transaction, server.identity_file.into_iter().collect(), server.ssh_hops)?;
        }
        transaction
            .execute(
                "DELETE FROM remote_cleanup_queue WHERE server_id=?1",
                [server_id],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        drop(connection);
        if delete_credential {
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", server_id) {
                let _ = entry.delete_credential();
            }
        }
        if let Ok(mut passwords) = self.session_passwords.lock() { passwords.remove(server_id); }
        if let Ok(mut errors) = self.credential_errors.lock() { errors.remove(server_id); }
        self.retry_credential_reclaims();
        Ok(())
    }

    fn reclaim_hops(&self, hops: &[SshHop]) -> Result<(), String> {
        for hop in hops {
            self.reclaim_imported_key(hop.identity_file.as_deref())?;
            let Some(id) = hop.credential_id.as_deref().filter(|id| id.strip_prefix("racktop-hop-").is_some_and(|s| Uuid::parse_str(s).is_ok())) else { continue };
            let mut references: Vec<SshHop> = Vec::new();
            let connection = self.connection.lock().map_err(|e| e.to_string())?;
            let mut routes = connection.prepare("SELECT ssh_hops_json FROM servers").map_err(|e| e.to_string())?;
            let rows = routes.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
            for row in rows {
                references.extend(serde_json::from_str::<Vec<SshHop>>(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?);
            }
            let mut statement = connection.prepare("SELECT server_json FROM remote_cleanup_queue").map_err(|e| e.to_string())?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
            for row in rows {
                references.extend(serde_json::from_str::<Server>(&row.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?.ssh_hops);
            }
            if !references.iter().any(|hop| hop.credential_id.as_deref() == Some(id)) {
                let entry = keyring::Entry::new("com.racktop.desktop", id).map_err(|_| "无法访问待回收跳板凭证".to_string())?;
                match entry.delete_credential() {
                    Ok(()) | Err(keyring::Error::NoEntry) => {},
                    Err(_) => return Err("跳板凭证回收失败，将稍后重试".into()),
                }
            }
        }
        Ok(())
    }

    fn reclaim_imported_key(&self, candidate: Option<&str>) -> Result<(), String> {
        let Some(candidate) = candidate else { return Ok(()) };
        let expanded = crate::ssh_keys::expand_identity_path(candidate);
        let path = match expanded.canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("暂时无法访问待回收私钥，将稍后重试".into()),
        };
        let directory = self.path.parent().unwrap_or(Path::new(".")).join("ssh-keys");
        let directory = match directory.canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("暂时无法访问私钥存储目录，将稍后重试".into()),
        };
        // Only UUID copies created inside this application's private key store.
        if path.parent() != Some(directory.as_path())
            || path.extension().and_then(|s| s.to_str()) != Some("key")
            || path.file_stem().and_then(|s| s.to_str()).and_then(|s| Uuid::parse_str(s).ok()).is_none() {
            return Ok(());
        }
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        // A missing/inaccessible/unexpanded reference is not proof that this
        // file is unused. Keep it until every reference can be resolved.
        let keeps_key = |reference: &str| {
            crate::ssh_keys::expand_identity_path(reference).canonicalize()
                .map(|reference| reference == path).unwrap_or(true)
        };
        let mut statement = connection.prepare("SELECT identity_file FROM servers WHERE identity_file IS NOT NULL").map_err(|e| e.to_string())?;
        let references = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for reference in references {
            if keeps_key(&reference.map_err(|e| e.to_string())?) { return Ok(()) }
        }
        let mut statement = connection.prepare("SELECT ssh_hops_json FROM servers").map_err(|e| e.to_string())?;
        let routes = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for route in routes {
            let hops: Vec<SshHop> = serde_json::from_str(&route.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            if hops.iter().any(|hop| hop.identity_file.as_deref().is_some_and(keeps_key)) { return Ok(()); }
        }
        let mut statement = connection.prepare("SELECT server_json FROM remote_cleanup_queue").map_err(|e| e.to_string())?;
        let references = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        for reference in references {
            let server: Server = serde_json::from_str(&reference.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            if server.identity_file.as_deref().is_some_and(keeps_key) || server.ssh_hops.iter().any(|hop| hop.identity_file.as_deref().is_some_and(keeps_key)) { return Ok(()) }
        }
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("无法回收导入的私钥：{e}")),
        }
    }

    pub fn get_password(&self, id: &str, allow_prompt: bool) -> Result<Option<String>, String> {
        if let Some(password) = self
            .session_passwords
            .lock()
            .map_err(|error| error.to_string())?
            .get(id)
            .cloned()
        {
            return Ok(Some(password));
        }
        let credential_state = self.credential_storage_state(id)?;
        if credential_state == "denied" && !allow_prompt {
            return Err("系统钥匙串访问已被拒绝；请在服务器详情页手动重新连接".into());
        }
        if credential_state == "none" {
            return Ok(None);
        }
        if !allow_prompt {
            if let Some(error) = self
                .credential_errors
                .lock()
                .map_err(|error| error.to_string())?
                .get(id)
                .cloned()
            {
                return Err(error);
            }
        } else {
            self.credential_errors
                .lock()
                .map_err(|error| error.to_string())?
                .remove(id);
        }
        if let Some(error) = self
            .credential_errors
            .lock()
            .map_err(|error| error.to_string())?
            .get(id)
            .cloned()
        {
            return Err(error);
        }
        let entry =
            keyring::Entry::new("com.racktop.desktop", id).map_err(|error| error.to_string())?;
        match entry.get_password() {
            Ok(password) => {
                self.session_passwords
                    .lock()
                    .map_err(|error| error.to_string())?
                    .insert(id.to_string(), password.clone());
                self.set_credential_storage_state(id, "enabled")?;
                Ok(Some(password))
            }
            Err(keyring::Error::NoEntry) => {
                self.set_credential_storage_state(id, "none")?;
                Ok(None)
            }
            Err(error) => {
                let message = format!("无法读取系统安全凭据：{error}");
                self.set_credential_storage_state(id, "denied")?;
                self.credential_errors
                    .lock()
                    .map_err(|lock_error| lock_error.to_string())?
                    .insert(id.to_string(), message.clone());
                Err(message)
            }
        }
    }

    pub(crate) fn ssh_route_revision(&self, id: &str) -> Result<i64, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.query_row("SELECT ssh_route_revision FROM servers WHERE id=?1", [id], |row| row.get(0))
            .map_err(|error| error.to_string())
    }

    fn credential_storage_state(&self, id: &str) -> Result<String, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection
            .query_row(
                "SELECT credential_storage_state FROM servers WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())
    }

    fn set_credential_storage_state(&self, id: &str, state: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection
            .execute(
                "UPDATE servers SET credential_storage_state=?2 WHERE id=?1",
                params![id, state],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn update_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        timestamp: Option<i64>,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.execute("UPDATE servers SET status=?2,last_error=?3,last_seen_at=COALESCE(?4,last_seen_at) WHERE id=?1", params![id, status, error, timestamp]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn save_snapshot(&self, snapshot: &Snapshot) -> Result<(), String> {
        let settings = self.get_settings()?;
        if !settings.history_enabled {
            return Ok(());
        }
        let server = self.get_server(&snapshot.server_id)?;
        let memory_utilization = if snapshot.system.memory_total_bytes > 0 {
            snapshot.system.memory_used_bytes as f64 / snapshot.system.memory_total_bytes as f64
                * 100.0
        } else {
            0.0
        };
        let swap_utilization = if snapshot.system.swap_total_bytes > 0 {
            snapshot.system.swap_used_bytes as f64 / snapshot.system.swap_total_bytes as f64 * 100.0
        } else {
            0.0
        };
        let gpu_map: HashMap<String, f64> = snapshot
            .gpus
            .iter()
            .map(|gpu| (gpu.uuid.clone(), gpu.utilization))
            .collect();
        let gpu_memory_map: HashMap<String, f64> = snapshot
            .gpus
            .iter()
            .map(|gpu| {
                (
                    gpu.uuid.clone(),
                    if gpu.memory_total_mb > 0.0 {
                        (gpu.memory_used_mb / gpu.memory_total_mb * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    },
                )
            })
            .collect();
        let gpu_occupancy_map = gpu_other_user_occupancies(snapshot);
        let next_sample = StoredHistorySample {
            cpu_utilization: snapshot.system.cpu_utilization,
            memory_utilization,
            gpu_utilizations: gpu_map,
            gpu_memory_utilizations: gpu_memory_map,
        };
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let previous = transaction.query_row(
            "SELECT cpu_utilization,memory_utilization,gpu_json,gpu_memory_json FROM snapshots WHERE server_id=?1 AND timestamp=?2",
            params![snapshot.server_id, snapshot.timestamp],
            |row| Ok(StoredHistorySample {
                cpu_utilization: row.get(0)?,
                memory_utilization: row.get(1)?,
                gpu_utilizations: serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default(),
                gpu_memory_utilizations: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
            }),
        ).optional().map_err(|error| error.to_string())?;
        transaction.execute(
            "INSERT INTO snapshots(server_id,timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,gpu_other_user_occupancy_json,payload_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(server_id,timestamp) DO UPDATE SET cpu_utilization=excluded.cpu_utilization,memory_utilization=excluded.memory_utilization,swap_utilization=excluded.swap_utilization,gpu_json=excluded.gpu_json,gpu_memory_json=excluded.gpu_memory_json,gpu_other_user_occupancy_json=excluded.gpu_other_user_occupancy_json,payload_json=excluded.payload_json",
            params![snapshot.server_id, snapshot.timestamp, next_sample.cpu_utilization, next_sample.memory_utilization, swap_utilization, serde_json::to_string(&next_sample.gpu_utilizations).unwrap_or_else(|_| "{}".into()), serde_json::to_string(&next_sample.gpu_memory_utilizations).unwrap_or_else(|_| "{}".into()), serde_json::to_string(&gpu_occupancy_map).unwrap_or_else(|_| "{}".into()), serde_json::to_string(snapshot).map_err(|error| error.to_string())?],
        ).map_err(|error| error.to_string())?;
        update_hourly_history_bucket(
            &transaction,
            &snapshot.server_id,
            snapshot.timestamp,
            previous.as_ref(),
            &next_sample,
        )?;
        compact_completed_tiers(&transaction, &snapshot.server_id, snapshot.timestamp)?;
        let cutoff = snapshot.timestamp - i64::from(server.history_retention_days) * 86_400;
        transaction
            .execute(
                "DELETE FROM history_hourly_buckets WHERE server_id=?1 AND timestamp < ?2",
                params![snapshot.server_id, hour_start(cutoff)],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn list_latest_snapshots(&self) -> Result<Vec<Snapshot>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare(
            "SELECT current.payload_json FROM snapshots current
             WHERE current.timestamp=(SELECT MAX(candidate.timestamp) FROM snapshots candidate WHERE candidate.server_id=current.server_id)
             ORDER BY current.server_id",
        ).map_err(|error| error.to_string())?;
        let payloads = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        Ok(payloads
            .filter_map(|payload| {
                payload
                    .ok()
                    .and_then(|value| serde_json::from_str::<Snapshot>(&value).ok())
            })
            .collect())
    }

    pub fn list_latest_gpu_uuids(&self) -> Result<HashMap<String, HashSet<String>>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT current.server_id,current.gpu_json FROM snapshots current
                 WHERE current.timestamp=(SELECT MAX(candidate.timestamp) FROM snapshots candidate WHERE candidate.server_id=current.server_id)",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        let mut latest = HashMap::new();
        for row in rows {
            let (server_id, gpu_json) = row.map_err(|error| error.to_string())?;
            let gpu_values: HashMap<String, f64> =
                serde_json::from_str(&gpu_json).unwrap_or_default();
            latest.insert(server_id, gpu_values.into_keys().collect());
        }
        Ok(latest)
    }

    pub fn import_remote_data(
        &self,
        server_id: &str,
        points: &[HistoryPoint],
        usage: &[UsagePoint],
        now: i64,
    ) -> Result<usize, String> {
        // A failed usage import must not commit a newer shared sync cursor.
        let usage_imported = self.import_remote_usage(server_id, usage, now)?;
        Ok(usage_imported + self.import_remote_history(server_id, points)?)
    }

    pub fn remote_history_cursor(&self, server_id: &str, now: i64) -> Result<i64, String> {
        let server = self.get_server(server_id)?;
        Ok(server
            .remote_history_last_sync_at
            .unwrap_or(now - 30 * 86_400)
            .saturating_sub(60))
    }

    /// Archive whole samples when their GPU UUID proves they came from another server.
    pub fn quarantine_foreign_remote_history(
        &self,
        server_id: &str,
        foreign_gpu_uuids: &HashSet<String>,
    ) -> Result<usize, String> {
        if foreign_gpu_uuids.is_empty() {
            return Ok(0);
        }
        let quarantined_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        prepare_usage_reconciliation(&transaction)?;
        transaction
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS remote_history_quarantine (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    server_id TEXT NOT NULL,
                    entity_type TEXT NOT NULL,
                    record_key TEXT NOT NULL,
                    foreign_gpu_uuids_json TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    quarantined_at INTEGER NOT NULL
                 );",
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS remote_history_quarantine_scans (
                    server_id TEXT PRIMARY KEY,
                    foreign_gpu_uuids_json TEXT NOT NULL,
                    scanned_at INTEGER NOT NULL,
                    FOREIGN KEY(server_id) REFERENCES servers(id) ON DELETE CASCADE
                 );",
            )
            .map_err(|error| error.to_string())?;
        let mut ordered_foreign_uuids: Vec<_> = foreign_gpu_uuids.iter().cloned().collect();
        ordered_foreign_uuids.sort();
        let foreign_uuids_json =
            serde_json::to_string(&ordered_foreign_uuids).map_err(|error| error.to_string())?;
        let previous_scan: Option<String> = transaction
            .query_row(
                "SELECT foreign_gpu_uuids_json FROM remote_history_quarantine_scans WHERE server_id=?1",
                [server_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if previous_scan.as_deref() == Some(foreign_uuids_json.as_str()) {
            transaction.commit().map_err(|error| error.to_string())?;
            return Ok(0);
        }

        let snapshots = {
            let mut statement = transaction
                .prepare("SELECT id,timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,gpu_other_user_occupancy_json,payload_json FROM snapshots WHERE server_id=?1 ORDER BY timestamp")
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([server_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, f64>(2)?,
                        row.get::<_, f64>(3)?,
                        row.get::<_, f64>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                })
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };
        let mut quarantined = 0usize;
        let mut removed_snapshots = false;
        for (id, timestamp, cpu, memory, swap, gpu_json, gpu_memory_json, occupancy_json, payload_json) in snapshots {
            let foreign_ids = row_foreign_gpu_uuids(
                &[&gpu_json, &gpu_memory_json, &occupancy_json],
                &payload_json,
                foreign_gpu_uuids,
            );
            if foreign_ids.is_empty() {
                continue;
            }
            let archived = serde_json::json!({
                "id": id,
                "timestamp": timestamp,
                "cpuUtilization": cpu,
                "memoryUtilization": memory,
                "swapUtilization": swap,
                "gpuJson": gpu_json,
                "gpuMemoryJson": gpu_memory_json,
                "gpuOtherUserOccupancyJson": occupancy_json,
                "payloadJson": payload_json,
            });
            transaction
                .execute(
                    "INSERT INTO remote_history_quarantine(server_id,entity_type,record_key,foreign_gpu_uuids_json,payload_json,quarantined_at) VALUES(?1,'snapshot',?2,?3,?4,?5)",
                    params![
                        server_id,
                        timestamp.to_string(),
                        serde_json::to_string(&foreign_ids).map_err(|error| error.to_string())?,
                        serde_json::to_string(&archived).map_err(|error| error.to_string())?,
                        quarantined_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            transaction
                .execute(
                    "DELETE FROM snapshots WHERE server_id=?1 AND timestamp=?2",
                    params![server_id, timestamp],
                )
                .map_err(|error| error.to_string())?;
            removed_snapshots = true;
            quarantined += 1;
        }

        let usage_rows = {
            let mut statement = transaction
                .prepare("SELECT timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds FROM usage_buckets WHERE server_id=?1 ORDER BY timestamp,gpu_uuid,username")
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([server_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, f64>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                })
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };
        for (timestamp, gpu_uuid, username, active_seconds, memory_mb_seconds, coverage_seconds) in usage_rows {
            if !foreign_gpu_uuids.contains(&gpu_uuid) {
                continue;
            }
            let archived = serde_json::json!({
                "timestamp": timestamp,
                "gpuUuid": gpu_uuid,
                "username": username,
                "activeSeconds": active_seconds,
                "memoryMbSeconds": memory_mb_seconds,
                "coverageSeconds": coverage_seconds,
            });
            transaction
                .execute(
                    "INSERT INTO remote_history_quarantine(server_id,entity_type,record_key,foreign_gpu_uuids_json,payload_json,quarantined_at) VALUES(?1,'usage',?2,?3,?4,?5)",
                    params![
                        server_id,
                        format!("{timestamp}|{gpu_uuid}|{username}"),
                        serde_json::to_string(std::slice::from_ref(&gpu_uuid)).map_err(|error| error.to_string())?,
                        serde_json::to_string(&archived).map_err(|error| error.to_string())?,
                        quarantined_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            transaction
                .execute(
                    "DELETE FROM usage_buckets WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid=?3 AND username=?4",
                    params![server_id, timestamp, gpu_uuid, username],
                )
                .map_err(|error| error.to_string())?;
            transaction.execute(
                "DELETE FROM usage_sources WHERE server_id=?1 AND hour=?2 AND gpu_uuid=?3 AND username=?4",
                params![server_id,timestamp,gpu_uuid,username],
            ).map_err(|error| error.to_string())?;
            transaction.execute(
                "DELETE FROM usage_reconciled WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid=?3 AND username=?4",
                params![server_id,timestamp,gpu_uuid,username],
            ).map_err(|error| error.to_string())?;
            transaction.execute(
                "DELETE FROM usage_legacy_minute_sources WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?2+3600 AND gpu_uuid=?3 AND username=?4",
                params![server_id,timestamp,gpu_uuid,username],
            ).map_err(|error| error.to_string())?;
            quarantined += 1;
        }
        if removed_snapshots {
            rebuild_server_hourly_history_buckets(&transaction, server_id)?;
        }
        if quarantined > 0 {
            let latest_trusted_snapshot = transaction
                .query_row(
                    "SELECT MAX(timestamp) FROM snapshots WHERE server_id=?1 AND timestamp<=?2",
                    params![server_id, quarantined_at + 300],
                    |row| row.get::<_, Option<i64>>(0),
                )
                .map_err(|error| error.to_string())?;
            transaction
                .execute(
                    "UPDATE servers SET remote_history_last_sync_at=?2 WHERE id=?1",
                    params![server_id, latest_trusted_snapshot],
                )
                .map_err(|error| error.to_string())?;
        }
        transaction
            .execute(
                "INSERT INTO remote_history_quarantine_scans(server_id,foreign_gpu_uuids_json,scanned_at) VALUES(?1,?2,?3)
                 ON CONFLICT(server_id) DO UPDATE SET foreign_gpu_uuids_json=excluded.foreign_gpu_uuids_json,scanned_at=excluded.scanned_at",
                params![server_id, foreign_uuids_json, quarantined_at],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(quarantined)
    }

    pub fn import_remote_history(
        &self,
        server_id: &str,
        points: &[HistoryPoint],
    ) -> Result<usize, String> {
        if points.is_empty() {
            return Ok(0);
        }
        let settings = self.get_settings()?;
        if !settings.history_enabled {
            return Ok(0);
        }
        let server = self.get_server(server_id)?;
        let latest = points
            .iter()
            .map(|point| point.timestamp)
            .max()
            .unwrap_or_default();
        let cutoff = latest - i64::from(server.history_retention_days) * 86_400;
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        let mut imported = 0usize;
        let mut imported_points = Vec::new();
        {
            let mut statement = transaction.prepare(
                "INSERT INTO snapshots(server_id,timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,gpu_other_user_occupancy_json,payload_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(server_id,timestamp) DO NOTHING"
            ).map_err(|error| error.to_string())?;
            for point in points.iter().filter(|point| point.timestamp >= cutoff) {
                let payload = serde_json::json!({
                    "gpuTemperatures": &point.gpu_temperatures_celsius,
                    "gpuPower": &point.gpu_power_watts,
                    "gpuFan": &point.gpu_fan_speeds_percent,
                });
                let inserted = statement
                    .execute(params![
                        server_id,
                        point.timestamp,
                        point.cpu_utilization,
                        point.memory_utilization,
                        point.swap_utilization,
                        serde_json::to_string(&point.gpu_utilizations)
                            .map_err(|error| error.to_string())?,
                        serde_json::to_string(&point.gpu_memory_utilizations)
                            .map_err(|error| error.to_string())?,
                        serde_json::to_string(&point.gpu_other_user_occupancies)
                            .map_err(|error| error.to_string())?,
                        serde_json::to_string(&payload).map_err(|error| error.to_string())?,
                    ])
                    .map_err(|error| error.to_string())?;
                imported += inserted;
                if inserted > 0 {
                    imported_points.push(point);
                }
            }
        }
        for point in imported_points {
            let sample = StoredHistorySample {
                cpu_utilization: point.cpu_utilization,
                memory_utilization: point.memory_utilization,
                gpu_utilizations: point.gpu_utilizations.clone(),
                gpu_memory_utilizations: point.gpu_memory_utilizations.clone(),
            };
            update_hourly_history_bucket(&transaction, server_id, point.timestamp, None, &sample)?;
        }
        compact_server_snapshot_history(&transaction, server_id, latest)?;
        transaction
            .execute(
                "DELETE FROM history_hourly_buckets WHERE server_id=?1 AND timestamp < ?2",
                params![server_id, hour_start(cutoff)],
            )
            .map_err(|error| error.to_string())?;
        transaction.execute(
            "UPDATE servers SET remote_history_last_sync_at=MAX(COALESCE(remote_history_last_sync_at,0),?2) WHERE id=?1",
            params![server_id, latest],
        ).map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(imported)
    }

    pub fn import_remote_usage(
        &self,
        server_id: &str,
        points: &[UsagePoint],
        now: i64,
    ) -> Result<usize, String> {
        if points.is_empty() {
            return Ok(0);
        }
        let cutoff = now - 90 * 86_400;
        let completed_hour_end = hour_start(now);
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        prepare_usage_reconciliation(&transaction)?;
        let mut hours = HashSet::new();
        for point in points.iter().filter(|point| {
            point.timestamp >= cutoff
                && point.timestamp <= now + 300
                && matches!(point.bucket_seconds, 60 | 3_600)
                && (point.bucket_seconds == 60 || point.timestamp < completed_hour_end)
        }) {
            hours.insert(hour_start(point.timestamp));
        }
        for &hour in &hours { capture_existing_usage(&transaction, server_id, hour)?; }
        for point in points.iter().filter(|point| {
            point.timestamp >= cutoff && point.timestamp <= now + 300
                && matches!(point.bucket_seconds, 60 | 3_600)
                && (point.bucket_seconds == 60 || point.timestamp < completed_hour_end)
        }) {
            if point.bucket_seconds == 60 {
                let already_local_or_legacy: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM local_usage_minutes WHERE server_id=?1 AND timestamp=?2)
                       OR EXISTS(SELECT 1 FROM usage_legacy_minute_sources WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid=?3 AND username=?4)",
                    params![server_id,point.timestamp,point.gpu_uuid,point.username], |row| row.get(0),
                ).map_err(|error| error.to_string())?;
                if already_local_or_legacy { continue; }
                transaction.execute("INSERT OR IGNORE INTO remote_usage_minutes VALUES(?1,?2)", params![server_id,point.timestamp]).map_err(|error| error.to_string())?;
            } else {
                transaction.execute("INSERT OR IGNORE INTO remote_usage_hours VALUES(?1,?2)", params![server_id,hour_start(point.timestamp)]).map_err(|error| error.to_string())?;
            }
            record_usage_source(&transaction, server_id, point, if point.bucket_seconds == 60 { 0 } else { 1 })?;
        }
        let mut imported = 0;
        for hour in hours { imported += reconcile_usage_hour(&transaction, server_id, hour)?; }
        prune_usage_sources(&transaction, server_id, cutoff)?;
        transaction
            .execute(
                "DELETE FROM usage_buckets WHERE server_id=?1 AND timestamp < ?2",
                params![server_id, cutoff],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "DELETE FROM local_usage_minutes WHERE server_id=?1 AND timestamp < ?2",
                params![server_id, cutoff],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "DELETE FROM remote_usage_minutes WHERE server_id=?1 AND timestamp < ?2",
                params![server_id, cutoff],
            )
            .map_err(|error| error.to_string())?;
        transaction.execute("DELETE FROM remote_usage_hours WHERE server_id=?1 AND timestamp < ?2", params![server_id, cutoff]).map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(imported)
    }

    pub fn save_local_usage(&self, snapshot: &Snapshot) -> Result<usize, String> {
        if !self.get_settings()?.history_enabled || snapshot.gpus.is_empty() {
            return Ok(0);
        }
        let timestamp = snapshot.timestamp - snapshot.timestamp.rem_euclid(60);
        let cutoff = timestamp - 90 * 86_400;
        let mut connection = self.connection.lock().map_err(|error| error.to_string())?;
        let transaction = connection
            .transaction()
            .map_err(|error| error.to_string())?;
        prepare_usage_reconciliation(&transaction)?;
        let remote_claimed: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM remote_usage_minutes WHERE server_id=?1 AND timestamp=?2)",
            params![snapshot.server_id, timestamp], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        if remote_claimed {
            transaction.commit().map_err(|error| error.to_string())?;
            return Ok(0);
        }
        let claimed = transaction
            .execute(
                "INSERT OR IGNORE INTO local_usage_minutes(server_id,timestamp) VALUES(?1,?2)",
                params![snapshot.server_id, timestamp],
            )
            .map_err(|error| error.to_string())?;
        if claimed == 0 {
            transaction.commit().map_err(|error| error.to_string())?;
            return Ok(0);
        }
        capture_existing_usage(&transaction, &snapshot.server_id, hour_start(timestamp))?;

        let gpu_uuids: HashSet<&str> = snapshot.gpus.iter().map(|gpu| gpu.uuid.as_str()).collect();
        let mut memory_by_user: HashMap<(&str, &str), f64> = HashMap::new();
        for process in snapshot.processes.iter().filter(|process| {
            gpu_uuids.contains(process.gpu_uuid.as_str())
                && is_attributable_gpu_process(&process.username, &process.command)
        }) {
            *memory_by_user
                .entry((process.gpu_uuid.as_str(), process.username.as_str()))
                .or_default() += process.memory_used_mb.max(0.0);
        }
        let mut inserted = 0usize;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO usage_sources(server_id,timestamp,hour,gpu_uuid,username,kind,active_seconds,memory_mb_seconds,coverage_seconds)
                 VALUES(?1,?2,?2-?2%3600,?3,?4,2,?5,?6,60)"
            ).map_err(|error| error.to_string())?;
            for gpu in &snapshot.gpus {
                inserted += statement
                    .execute(params![
                        snapshot.server_id,
                        timestamp,
                        gpu.uuid,
                        USAGE_COVERAGE_USER,
                        0,
                        0.0
                    ])
                    .map_err(|error| error.to_string())?;
            }
            for ((gpu_uuid, username), memory_mb) in memory_by_user {
                inserted += statement
                    .execute(params![
                        snapshot.server_id,
                        timestamp,
                        gpu_uuid,
                        username,
                        60,
                        memory_mb * 60.0
                    ])
                    .map_err(|error| error.to_string())?;
            }
        }
        reconcile_usage_hour(&transaction, &snapshot.server_id, hour_start(timestamp))?;
        prune_usage_sources(&transaction, &snapshot.server_id, cutoff)?;
        transaction
            .execute(
                "DELETE FROM usage_buckets WHERE server_id=?1 AND timestamp < ?2",
                params![snapshot.server_id, cutoff],
            )
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "DELETE FROM local_usage_minutes WHERE server_id=?1 AND timestamp < ?2",
                params![snapshot.server_id, cutoff],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        Ok(inserted)
    }

    pub fn get_usage_distribution(
        &self,
        server_id: &str,
        from_timestamp: i64,
        requested_days: i64,
    ) -> Result<UsageDistribution, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let from_timestamp = hour_start(from_timestamp);
        let completed_hour_end = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        let completed_hour_end = hour_start(completed_hour_end);
        let mut statement = connection.prepare(
            "SELECT username,SUM(active_seconds),SUM(memory_mb_seconds) FROM usage_buckets WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?4 AND username<>?3 GROUP BY username ORDER BY SUM(active_seconds) DESC"
        ).map_err(|error| error.to_string())?;
        let users = statement
            .query_map(
                params![
                    server_id,
                    from_timestamp,
                    USAGE_COVERAGE_USER,
                    completed_hour_end
                ],
                |row| {
                    Ok(UsageUserAggregate {
                        username: row.get(0)?,
                        active_seconds: row.get(1)?,
                        memory_mb_seconds: row.get(2)?,
                    })
                },
            )
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let covered_days = connection.query_row(
            "SELECT COUNT(DISTINCT date(timestamp,'unixepoch')) FROM usage_buckets WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?3",
            params![server_id, from_timestamp, completed_hour_end], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        let coverage_gpu_seconds = connection.query_row(
            "SELECT COALESCE(SUM(coverage),0) FROM (SELECT timestamp,gpu_uuid,MAX(coverage_seconds) AS coverage FROM usage_buckets WHERE server_id=?1 AND timestamp>=?2 AND timestamp<?3 GROUP BY timestamp,gpu_uuid)",
            params![server_id, from_timestamp, completed_hour_end], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        Ok(UsageDistribution {
            users,
            covered_days,
            requested_days,
            coverage_gpu_seconds,
        })
    }

    pub fn get_history(
        &self,
        server_id: &str,
        from_timestamp: i64,
    ) -> Result<Vec<HistoryPoint>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare("SELECT timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,gpu_other_user_occupancy_json,payload_json FROM snapshots WHERE server_id=?1 AND timestamp>=?2 ORDER BY timestamp").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![server_id, from_timestamp], |row| {
                let gpu_json: String = row.get(4)?;
                let gpu_memory_json: String = row.get(5)?;
                let gpu_other_user_occupancy_json: String = row.get(6)?;
                let payload_json: String = row.get(7)?;
                let cpu_utilization = row.get(1)?;
                let memory_utilization = row.get(2)?;
                let swap_utilization = row.get(3)?;
                let gpu_utilizations: HashMap<String, f64> =
                    serde_json::from_str(&gpu_json).unwrap_or_default();
                let gpu_memory_utilizations: HashMap<String, f64> =
                    serde_json::from_str(&gpu_memory_json).unwrap_or_default();
                let gpu_other_user_occupancies: HashMap<String, bool> =
                    serde_json::from_str(&gpu_other_user_occupancy_json).unwrap_or_default();
                let range: CompactedHistoryRange =
                    serde_json::from_str(&payload_json).unwrap_or_default();
                let snapshot: Option<Snapshot> = serde_json::from_str(&payload_json).ok();
                let gpu_temperatures_celsius = snapshot
                    .as_ref()
                    .map(|s| {
                        s.gpus
                            .iter()
                            .map(|gpu| (gpu.uuid.clone(), gpu.temperature_celsius))
                            .collect()
                    })
                    .unwrap_or_else(|| range.gpu_temperatures.clone());
                let gpu_power_watts = snapshot
                    .as_ref()
                    .map(|s| {
                        s.gpus
                            .iter()
                            .map(|gpu| (gpu.uuid.clone(), gpu.power_watts))
                            .collect()
                    })
                    .unwrap_or_else(|| range.gpu_power.clone());
                let gpu_fan_speeds_percent = snapshot
                    .as_ref()
                    .map(|s| {
                        s.gpus
                            .iter()
                            .map(|gpu| (gpu.uuid.clone(), gpu.fan_speed_percent))
                            .collect()
                    })
                    .unwrap_or_else(|| range.gpu_fan.clone());
                let compacted = range.history_range_version == 1;
                Ok(HistoryPoint {
                    telemetry_ranges: snapshot
                        .as_ref()
                        .map(GpuTelemetryRanges::from_snapshot)
                        .unwrap_or_else(|| range.telemetry_ranges.clone()),
                    timestamp: row.get(0)?,
                    is_compacted: compacted,
                    cpu_utilization,
                    memory_utilization,
                    swap_utilization,
                    gpu_temperatures_celsius,
                    gpu_power_watts,
                    gpu_fan_speeds_percent,
                    cpu_min: if compacted {
                        range.cpu_min
                    } else {
                        cpu_utilization
                    },
                    cpu_max: if compacted {
                        range.cpu_max
                    } else {
                        cpu_utilization
                    },
                    memory_min: if compacted {
                        range.memory_min
                    } else {
                        memory_utilization
                    },
                    memory_max: if compacted {
                        range.memory_max
                    } else {
                        memory_utilization
                    },
                    swap_min: if compacted {
                        range.swap_min
                    } else {
                        swap_utilization
                    },
                    swap_max: if compacted {
                        range.swap_max
                    } else {
                        swap_utilization
                    },
                    gpu_mins: if compacted {
                        range.gpu_mins
                    } else {
                        gpu_utilizations.clone()
                    },
                    gpu_maxes: if compacted {
                        range.gpu_maxes
                    } else {
                        gpu_utilizations.clone()
                    },
                    gpu_memory_mins: if compacted {
                        range.gpu_memory_mins
                    } else {
                        gpu_memory_utilizations.clone()
                    },
                    gpu_memory_maxes: if compacted {
                        range.gpu_memory_maxes
                    } else {
                        gpu_memory_utilizations.clone()
                    },
                    gpu_utilizations,
                    gpu_memory_utilizations,
                    gpu_other_user_occupancies,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn get_recent_history(
        &self,
        server_id: &str,
        from_timestamp: i64,
    ) -> Result<Vec<HistoryPoint>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare("SELECT timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,gpu_other_user_occupancy_json,payload_json FROM snapshots WHERE server_id=?1 AND timestamp>=?2 ORDER BY timestamp").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![server_id, from_timestamp], |row| {
                let cpu_utilization = row.get(1)?;
                let memory_utilization = row.get(2)?;
                let swap_utilization = row.get(3)?;
                let gpu_utilizations: HashMap<String, f64> =
                    serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
                let gpu_memory_utilizations: HashMap<String, f64> =
                    serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default();
                let gpu_other_user_occupancies: HashMap<String, bool> =
                    serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default();
                let payload_json: String = row.get(7)?;
                let snapshot: Option<Snapshot> = serde_json::from_str(&payload_json).ok();
                let range: CompactedHistoryRange =
                    serde_json::from_str(&payload_json).unwrap_or_default();
                Ok(HistoryPoint {
                    telemetry_ranges: snapshot
                        .as_ref()
                        .map(GpuTelemetryRanges::from_snapshot)
                        .unwrap_or_else(|| range.telemetry_ranges.clone()),
                    timestamp: row.get(0)?,
                    is_compacted: false,
                    cpu_utilization,
                    memory_utilization,
                    swap_utilization,
                    cpu_min: cpu_utilization,
                    cpu_max: cpu_utilization,
                    memory_min: memory_utilization,
                    memory_max: memory_utilization,
                    swap_min: swap_utilization,
                    swap_max: swap_utilization,
                    gpu_mins: gpu_utilizations.clone(),
                    gpu_maxes: gpu_utilizations.clone(),
                    gpu_memory_mins: gpu_memory_utilizations.clone(),
                    gpu_memory_maxes: gpu_memory_utilizations.clone(),
                    gpu_utilizations,
                    gpu_memory_utilizations,
                    gpu_temperatures_celsius: snapshot
                        .as_ref()
                        .map(|value| {
                            value
                                .gpus
                                .iter()
                                .map(|gpu| (gpu.uuid.clone(), gpu.temperature_celsius))
                                .collect()
                        })
                        .unwrap_or_else(|| range.gpu_temperatures),
                    gpu_power_watts: snapshot
                        .as_ref()
                        .map(|value| {
                            value
                                .gpus
                                .iter()
                                .map(|gpu| (gpu.uuid.clone(), gpu.power_watts))
                                .collect()
                        })
                        .unwrap_or_else(|| range.gpu_power),
                    gpu_fan_speeds_percent: snapshot
                        .as_ref()
                        .map(|value| {
                            value
                                .gpus
                                .iter()
                                .map(|gpu| (gpu.uuid.clone(), gpu.fan_speed_percent))
                                .collect()
                        })
                        .unwrap_or_else(|| range.gpu_fan),
                    gpu_other_user_occupancies,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn get_compacted_history(
        &self,
        server_id: &str,
        from_timestamp: i64,
        bucket_seconds: i64,
    ) -> Result<Vec<HistoryPoint>, String> {
        let bucket_seconds = bucket_seconds.max(60);
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut buckets: BTreeMap<i64, TrendHistoryBucket> = BTreeMap::new();
        let mut statement = connection.prepare(
            "SELECT timestamp,cpu_utilization,memory_utilization,swap_utilization,gpu_json,gpu_memory_json,payload_json FROM snapshots WHERE server_id=?1 AND timestamp>=?2 ORDER BY timestamp"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(params![server_id, from_timestamp], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (timestamp, cpu, memory, swap, gpu_json, gpu_memory_json, payload_json) =
                row.map_err(|error| error.to_string())?;
            add_trend_sample(
                buckets
                    .entry(bucket_start(timestamp, bucket_seconds))
                    .or_default(),
                cpu,
                memory,
                swap,
                &gpu_json,
                &gpu_memory_json,
                &payload_json,
            );
        }
        Ok(buckets
            .into_iter()
            .map(|(timestamp, bucket)| trend_history_point(timestamp, bucket))
            .collect())
    }

    pub fn get_history_heatmap(
        &self,
        server_id: &str,
        from_timestamp: i64,
        timezone_offset_seconds: i64,
        gpu_uuids: &[String],
    ) -> Result<Vec<HistoryHeatmapPoint>, String> {
        const BUCKET_SECONDS: i64 = 3 * 60 * 60;
        let offset = timezone_offset_seconds.clamp(-86_400, 86_400);
        let requested_gpus: HashSet<&str> = gpu_uuids.iter().map(String::as_str).collect();
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare(
            "SELECT ((timestamp + ?3) / ?4) * ?4 - ?3 AS bucket,
                    sample_count,cpu_sum,memory_sum,gpu_utilization_sums_json,gpu_utilization_counts_json,gpu_memory_sums_json,gpu_memory_counts_json
             FROM history_hourly_buckets
             WHERE server_id=?1 AND timestamp>=?2
             ORDER BY timestamp"
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map(
                params![
                    server_id,
                    hour_start(from_timestamp),
                    offset,
                    BUCKET_SECONDS
                ],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, f64>(2)?,
                        row.get::<_, f64>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                    ))
                },
            )
            .map_err(|error| error.to_string())?;
        let mut accumulators: BTreeMap<i64, HeatmapAccumulator> = BTreeMap::new();
        for row in rows {
            let (
                timestamp,
                sample_count,
                cpu_sum,
                memory_sum,
                gpu_sums_json,
                gpu_counts_json,
                gpu_memory_sums_json,
                gpu_memory_counts_json,
            ) = row.map_err(|error| error.to_string())?;
            let accumulator = accumulators.entry(timestamp).or_default();
            accumulator.sample_count += sample_count;
            accumulator.cpu_sum += cpu_sum;
            accumulator.memory_sum += memory_sum;
            let gpu_counts: HashMap<String, i64> =
                serde_json::from_str(&gpu_counts_json).unwrap_or_default();
            for (gpu_uuid, value) in
                serde_json::from_str::<HashMap<String, f64>>(&gpu_sums_json).unwrap_or_default()
            {
                if !requested_gpus.contains(gpu_uuid.as_str()) {
                    continue;
                }
                let count = gpu_counts.get(&gpu_uuid).copied().unwrap_or_default();
                let total = accumulator.gpu_utilizations.entry(gpu_uuid).or_default();
                total.0 += value;
                total.1 += count;
            }
            let gpu_memory_counts: HashMap<String, i64> =
                serde_json::from_str(&gpu_memory_counts_json).unwrap_or_default();
            for (gpu_uuid, value) in
                serde_json::from_str::<HashMap<String, f64>>(&gpu_memory_sums_json)
                    .unwrap_or_default()
            {
                if !requested_gpus.contains(gpu_uuid.as_str()) {
                    continue;
                }
                let count = gpu_memory_counts
                    .get(&gpu_uuid)
                    .copied()
                    .unwrap_or_default();
                let total = accumulator
                    .gpu_memory_utilizations
                    .entry(gpu_uuid)
                    .or_default();
                total.0 += value;
                total.1 += count;
            }
        }
        Ok(accumulators
            .into_iter()
            .map(|(timestamp, accumulator)| {
                let samples = accumulator.sample_count.max(1) as f64;
                HistoryHeatmapPoint {
                    timestamp,
                    sample_count: accumulator.sample_count,
                    cpu_utilization: (accumulator.cpu_sum / samples).clamp(0.0, 100.0),
                    memory_utilization: (accumulator.memory_sum / samples).clamp(0.0, 100.0),
                    gpu_utilizations: accumulator
                        .gpu_utilizations
                        .into_iter()
                        .filter_map(|(uuid, (sum, count))| {
                            (count > 0).then_some((uuid, (sum / count as f64).clamp(0.0, 100.0)))
                        })
                        .collect(),
                    gpu_memory_utilizations: accumulator
                        .gpu_memory_utilizations
                        .into_iter()
                        .filter_map(|(uuid, (sum, count))| {
                            (count > 0).then_some((uuid, (sum / count as f64).clamp(0.0, 100.0)))
                        })
                        .collect(),
                }
            })
            .collect())
    }

    pub fn get_disk_scan(&self, server_id: &str) -> Result<Option<DiskScanState>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let payload: Option<String> = connection.query_row("SELECT payload_json FROM disk_scans WHERE server_id=?1", [server_id], |row| row.get(0)).optional().map_err(|error| error.to_string())?;
        payload.map(|value| serde_json::from_str(&value).map_err(|error| error.to_string())).transpose()
    }

    pub fn save_disk_scan(&self, state: &DiskScanState) -> Result<(), String> {
        let payload = serde_json::to_string(state).map_err(|error| error.to_string())?;
        self.connection.lock().map_err(|error| error.to_string())?.execute(
            "INSERT INTO disk_scans(server_id,payload_json) VALUES(?1,?2) ON CONFLICT(server_id) DO UPDATE SET payload_json=excluded.payload_json",
            params![state.server_id, payload],
        ).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let json: Option<String> = connection
            .query_row(
                "SELECT value_json FROM settings WHERE key='app'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        json.map(|value| serde_json::from_str(&value).map_err(|error| error.to_string()))
            .transpose()
            .map(|value| value.unwrap_or_default())
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings).map_err(|error| error.to_string())?;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.execute("INSERT INTO settings(key,value_json) VALUES('app',?1) ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json", [json]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn list_idle_reservations(&self) -> Result<Vec<IdleReservation>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare(
            "SELECT id,name,filters_json,created_at,expires_at,notify_mode,status,matched_gpu_keys_json,current_available_gpu_keys_json,pending_confirmation_gpu_keys_json FROM idle_reservations ORDER BY created_at DESC",
        ).map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let filters_json: String = row.get(2)?;
                let matched_json: String = row.get(7)?;
                let current_json: String = row.get(8)?;
                let pending_json: String = row.get(9)?;
                Ok(IdleReservation {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    filters: serde_json::from_str(&filters_json).unwrap_or(serde_json::Value::Null),
                    created_at: row.get(3)?,
                    expires_at: row.get(4)?,
                    notify_mode: row.get(5)?,
                    status: row.get(6)?,
                    matched_gpu_keys: serde_json::from_str(&matched_json).unwrap_or_default(),
                    current_available_gpu_keys: serde_json::from_str(&current_json)
                        .unwrap_or_default(),
                    pending_confirmation_gpu_keys: serde_json::from_str(&pending_json)
                        .unwrap_or_default(),
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn save_idle_reservation(
        &self,
        reservation: IdleReservation,
    ) -> Result<IdleReservation, String> {
        if reservation.id.trim().is_empty() || reservation.name.trim().is_empty() {
            return Err("预约名称不能为空".into());
        }
        if !matches!(reservation.notify_mode.as_str(), "once" | "continuous") {
            return Err("预约通知方式无效".into());
        }
        if !matches!(
            reservation.status.as_str(),
            "active" | "paused" | "completed" | "expired"
        ) {
            return Err("预约状态无效".into());
        }
        let filters_json =
            serde_json::to_string(&reservation.filters).map_err(|error| error.to_string())?;
        let matched_json = serde_json::to_string(&reservation.matched_gpu_keys)
            .map_err(|error| error.to_string())?;
        let current_json = serde_json::to_string(&reservation.current_available_gpu_keys)
            .map_err(|error| error.to_string())?;
        let pending_json = serde_json::to_string(&reservation.pending_confirmation_gpu_keys)
            .map_err(|error| error.to_string())?;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.execute(
            "INSERT INTO idle_reservations(id,name,filters_json,created_at,expires_at,notify_mode,status,matched_gpu_keys_json,current_available_gpu_keys_json,pending_confirmation_gpu_keys_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name,filters_json=excluded.filters_json,expires_at=excluded.expires_at,notify_mode=excluded.notify_mode,status=excluded.status,matched_gpu_keys_json=excluded.matched_gpu_keys_json,current_available_gpu_keys_json=excluded.current_available_gpu_keys_json,pending_confirmation_gpu_keys_json=excluded.pending_confirmation_gpu_keys_json",
            params![reservation.id, reservation.name.trim(), filters_json, reservation.created_at, reservation.expires_at, reservation.notify_mode, reservation.status, matched_json, current_json, pending_json],
        ).map_err(|error| error.to_string())?;
        Ok(IdleReservation {
            name: reservation.name.trim().to_string(),
            ..reservation
        })
    }

    pub fn delete_idle_reservation(&self, id: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection
            .execute("DELETE FROM idle_reservations WHERE id=?1", [id])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let mut statement = connection.prepare("SELECT id,name,kind,source_server_id,source_path,source_exists,source_is_directory,source_size_bytes,source_file_count,source_modified_at,dataset_ids_json,model_ids_json,targets_json,created_at,updated_at,last_sync_at,status,last_error FROM projects ORDER BY CASE kind WHEN 'project' THEN 0 ELSE 1 END, updated_at DESC").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let dataset_ids_json: String = row.get(10)?;
                let model_ids_json: String = row.get(11)?;
                let targets_json: String = row.get(12)?;
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    kind: row.get(2)?,
                    source_server_id: row.get(3)?,
                    source_path: row.get(4)?,
                    source_exists: row.get::<_, i64>(5)? != 0,
                    source_is_directory: row.get::<_, i64>(6)? != 0,
                    source_size_bytes: row.get::<_, i64>(7)?.max(0) as u64,
                    source_file_count: row.get::<_, i64>(8)?.max(0) as u64,
                    source_modified_at: row.get(9)?,
                    dataset_ids: serde_json::from_str(&dataset_ids_json).unwrap_or_default(),
                    model_ids: serde_json::from_str(&model_ids_json).unwrap_or_default(),
                    targets: serde_json::from_str(&targets_json).unwrap_or_default(),
                    created_at: row.get(13)?,
                    updated_at: row.get(14)?,
                    last_sync_at: row.get(15)?,
                    status: row.get(16)?,
                    last_error: row.get(17)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn get_project(&self, project_id: &str) -> Result<Project, String> {
        self.list_projects()?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or_else(|| "项目不存在".into())
    }

    pub fn save_project(&self, draft: ProjectDraft) -> Result<Project, String> {
        let name = draft.name.trim();
        let source_path = draft.source_path.trim();
        if name.is_empty() || source_path.is_empty() {
            return Err("项目名称和主目录不能为空".into());
        }
        if !matches!(draft.kind.as_str(), "project" | "dataset" | "model") {
            return Err("同步对象类型无效".into());
        }
        if draft.kind != "project" && (!draft.dataset_ids.is_empty() || !draft.model_ids.is_empty())
        {
            return Err("只有项目可以关联数据集和模型".into());
        }
        let existing_projects = self.list_projects()?;
        if let Some(existing) = draft
            .id
            .as_ref()
            .and_then(|id| existing_projects.iter().find(|project| &project.id == id))
        {
            if existing.kind != draft.kind {
                return Err("创建后不能修改同步对象类型".into());
            }
        }
        if dangerous_sync_path(source_path) {
            return Err("主目录不能是根目录、Home 根目录或包含 ..".into());
        }
        let source_server = self.get_server(&draft.source_server_id)?;
        for target in &draft.targets {
            let target_path = target.path.trim();
            if dangerous_sync_path(target_path) {
                return Err("目标目录不能是根目录、Home 根目录或包含 ..".into());
            }
            let target_server = self.get_server(&target.server_id)?;
            if source_server.host.eq_ignore_ascii_case(&target_server.host)
                && source_server.port == target_server.port
                && source_server.username == target_server.username
                && project_paths_overlap(source_path, target_path)
            {
                return Err("主目录与目标目录不能在同一服务器上重合或相互包含".into());
            }
        }
        let known_dataset_ids: HashSet<String> = existing_projects
            .iter()
            .filter(|project| project.kind == "dataset")
            .map(|project| project.id.clone())
            .collect();
        let known_model_ids: HashSet<String> = existing_projects
            .iter()
            .filter(|project| project.kind == "model")
            .map(|project| project.id.clone())
            .collect();
        if draft
            .dataset_ids
            .iter()
            .any(|dataset_id| !known_dataset_ids.contains(dataset_id))
        {
            return Err("关联数据集不存在或类型无效".into());
        }
        if draft.dataset_ids.iter().collect::<HashSet<_>>().len() != draft.dataset_ids.len() {
            return Err("关联数据集不能重复".into());
        }
        if draft
            .model_ids
            .iter()
            .any(|model_id| !known_model_ids.contains(model_id))
        {
            return Err("关联模型不存在或类型无效".into());
        }
        if draft.model_ids.iter().collect::<HashSet<_>>().len() != draft.model_ids.len() {
            return Err("关联模型不能重复".into());
        }
        if draft
            .targets
            .iter()
            .any(|target| target.server_id == draft.source_server_id)
        {
            return Err("主服务器不能同时作为目标服务器".into());
        }
        if draft
            .targets
            .iter()
            .map(|target| &target.server_id)
            .collect::<HashSet<_>>()
            .len()
            != draft.targets.len()
        {
            return Err("目标服务器不能重复".into());
        }
        if draft
            .targets
            .iter()
            .any(|target| target.path.trim().is_empty())
        {
            return Err("每个目标服务器都必须指定目录".into());
        }
        let id = draft
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let previous_source: Option<(String, String, i64, i64, i64, i64, Option<i64>)> = connection.query_row("SELECT source_server_id,source_path,source_exists,source_is_directory,source_size_bytes,source_file_count,source_modified_at FROM projects WHERE id=?1", [&id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))).optional().map_err(|error| error.to_string())?;
        let same_source = previous_source
            .as_ref()
            .is_some_and(|(server_id, path, ..)| {
                server_id == &draft.source_server_id
                    && normalized_project_path(path) == normalized_project_path(source_path)
            });
        let source_exists = if same_source {
            previous_source.as_ref().map(|value| value.2).unwrap_or(0)
        } else {
            0
        };
        let source_is_directory = if same_source {
            previous_source.as_ref().map(|value| value.3).unwrap_or(0)
        } else {
            0
        };
        let source_size_bytes = if same_source {
            previous_source.as_ref().map(|value| value.4).unwrap_or(0)
        } else {
            0
        };
        let source_file_count = if same_source {
            previous_source.as_ref().map(|value| value.5).unwrap_or(0)
        } else {
            0
        };
        let source_modified_at = if same_source {
            previous_source.as_ref().and_then(|value| value.6)
        } else {
            None
        };
        let previous_targets: Vec<ProjectTarget> = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [&id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|error| error.to_string())?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let targets: Vec<ProjectTarget> = draft
            .targets
            .into_iter()
            .map(|target| {
                let previous = same_source
                    .then(|| {
                        previous_targets.iter().find(|item| {
                            item.server_id == target.server_id
                                && normalized_project_path(&item.path)
                                    == normalized_project_path(target.path.trim())
                        })
                    })
                    .flatten();
                ProjectTarget {
                    server_id: target.server_id,
                    path: target.path.trim().to_string(),
                    status: previous
                        .map(|item| item.status.clone())
                        .unwrap_or_else(|| "unknown".into()),
                    exists: previous.map(|item| item.exists).unwrap_or(false),
                    is_directory: previous.map(|item| item.is_directory).unwrap_or(false),
                    size_bytes: previous.map(|item| item.size_bytes).unwrap_or(0),
                    file_count: previous.map(|item| item.file_count).unwrap_or(0),
                    modified_at: previous.and_then(|item| item.modified_at),
                    last_checked_at: previous.and_then(|item| item.last_checked_at),
                    last_synced_at: previous.and_then(|item| item.last_synced_at),
                    synced_source_size_bytes: previous
                        .and_then(|item| item.synced_source_size_bytes),
                    synced_source_file_count: previous
                        .and_then(|item| item.synced_source_file_count),
                    synced_source_modified_at: previous
                        .and_then(|item| item.synced_source_modified_at),
                    synced_target_size_bytes: previous
                        .and_then(|item| item.synced_target_size_bytes),
                    synced_target_file_count: previous
                        .and_then(|item| item.synced_target_file_count),
                    synced_target_modified_at: previous
                        .and_then(|item| item.synced_target_modified_at),
                    error: None,
                }
            })
            .collect();
        let targets_json = serde_json::to_string(&targets).map_err(|error| error.to_string())?;
        let dataset_ids_json =
            serde_json::to_string(&draft.dataset_ids).map_err(|error| error.to_string())?;
        let model_ids_json =
            serde_json::to_string(&draft.model_ids).map_err(|error| error.to_string())?;
        connection.execute("INSERT INTO projects(id,name,kind,source_server_id,source_path,source_exists,source_is_directory,source_size_bytes,source_file_count,source_modified_at,dataset_ids_json,model_ids_json,targets_json,created_at,updated_at,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,'unknown') ON CONFLICT(id) DO UPDATE SET name=excluded.name,kind=excluded.kind,source_server_id=excluded.source_server_id,source_path=excluded.source_path,source_exists=excluded.source_exists,source_is_directory=excluded.source_is_directory,source_size_bytes=excluded.source_size_bytes,source_file_count=excluded.source_file_count,source_modified_at=excluded.source_modified_at,dataset_ids_json=excluded.dataset_ids_json,model_ids_json=excluded.model_ids_json,targets_json=excluded.targets_json,updated_at=excluded.updated_at", params![id, name, draft.kind, draft.source_server_id, source_path, source_exists, source_is_directory, source_size_bytes, source_file_count, source_modified_at, dataset_ids_json, model_ids_json, targets_json, now, now]).map_err(|error| error.to_string())?;
        if !same_source {
            connection
                .execute(
                    "UPDATE projects SET status='unknown',last_error=NULL WHERE id=?1",
                    [&id],
                )
                .map_err(|error| error.to_string())?;
        }
        drop(connection);
        self.list_projects()?
            .into_iter()
            .find(|project| project.id == id)
            .ok_or_else(|| "保存项目后无法读取项目".into())
    }

    pub fn update_project_checks(
        &self,
        project_id: &str,
        source_exists: bool,
        source_is_directory: bool,
        source_size_bytes: u64,
        source_file_count: u64,
        source_modified_at: Option<i64>,
        targets: &[ProjectTarget],
        status: &str,
        error: Option<&str>,
    ) -> Result<Project, String> {
        let targets_json = serde_json::to_string(targets).map_err(|error| error.to_string())?;
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        connection.execute("UPDATE projects SET source_exists=?2,source_is_directory=?3,source_size_bytes=?4,source_file_count=?5,source_modified_at=?6,targets_json=?7,status=?8,last_error=?9,updated_at=unixepoch() WHERE id=?1", params![project_id, source_exists, source_is_directory, source_size_bytes as i64, source_file_count as i64, source_modified_at, targets_json, status, error]).map_err(|error| error.to_string())?;
        drop(connection);
        self.list_projects()?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or_else(|| "项目不存在".into())
    }

    pub fn mark_project_syncing(
        &self,
        project_id: &str,
        target_server_id: &str,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let project_json: String = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [project_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let mut targets: Vec<ProjectTarget> =
            serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        let target = targets
            .iter_mut()
            .find(|item| item.server_id == target_server_id)
            .ok_or("目标服务器不属于此项目")?;
        target.status = "syncing".into();
        target.error = None;
        connection.execute("UPDATE projects SET targets_json=?2,status='syncing',last_error=NULL,updated_at=unixepoch() WHERE id=?1", params![project_id, serde_json::to_string(&targets).map_err(|error| error.to_string())?]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn mark_project_sync_failed(
        &self,
        project_id: &str,
        target_server_id: &str,
        error: &str,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let project_json: String = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [project_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let mut targets: Vec<ProjectTarget> =
            serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        if let Some(target) = targets
            .iter_mut()
            .find(|item| item.server_id == target_server_id)
        {
            target.status = "error".into();
            target.error = Some(error.chars().take(500).collect());
        }
        connection.execute("UPDATE projects SET targets_json=?2,status='error',last_error=?3,updated_at=unixepoch() WHERE id=?1", params![project_id, serde_json::to_string(&targets).map_err(|serialization_error| serialization_error.to_string())?, error.chars().take(500).collect::<String>()]).map_err(|database_error| database_error.to_string())?;
        Ok(())
    }

    pub fn mark_project_sync_paused(
        &self,
        project_id: &str,
        target_server_id: &str,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let project_json: String = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [project_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let mut targets: Vec<ProjectTarget> =
            serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        if let Some(target) = targets
            .iter_mut()
            .find(|item| item.server_id == target_server_id)
        {
            target.status = "paused".into();
            target.error = Some("同步已暂停，可继续同步".into());
        }
        connection.execute("UPDATE projects SET targets_json=?2,status='unknown',last_error=?3,updated_at=unixepoch() WHERE id=?1", params![project_id, serde_json::to_string(&targets).map_err(|error| error.to_string())?, "同步已暂停"]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn mark_project_sync_conflict(
        &self,
        project_id: &str,
        target_server_id: &str,
        error: &str,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let project_json: String = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [project_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let mut targets: Vec<ProjectTarget> =
            serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        if let Some(target) = targets
            .iter_mut()
            .find(|item| item.server_id == target_server_id)
        {
            target.status = "conflict".into();
            target.error = Some(error.chars().take(500).collect());
        }
        connection.execute("UPDATE projects SET targets_json=?2,status='error',last_error=?3,updated_at=unixepoch() WHERE id=?1", params![project_id, serde_json::to_string(&targets).map_err(|serialization_error| serialization_error.to_string())?, error.chars().take(500).collect::<String>()]).map_err(|database_error| database_error.to_string())?;
        Ok(())
    }

    pub fn mark_project_synced(
        &self,
        project_id: &str,
        target_server_id: &str,
        source_size_bytes: u64,
        source_file_count: u64,
        source_modified_at: Option<i64>,
        target_size_bytes: u64,
        target_file_count: u64,
        target_modified_at: Option<i64>,
        target_is_directory: bool,
    ) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs() as i64;
        let project_json: String = connection
            .query_row(
                "SELECT targets_json FROM projects WHERE id=?1",
                [project_id],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        let mut targets: Vec<ProjectTarget> =
            serde_json::from_str(&project_json).map_err(|error| error.to_string())?;
        if let Some(target) = targets
            .iter_mut()
            .find(|item| item.server_id == target_server_id)
        {
            target.status = "synced".into();
            target.exists = true;
            target.is_directory = target_is_directory;
            target.size_bytes = target_size_bytes;
            target.file_count = target_file_count;
            target.modified_at = target_modified_at;
            target.last_checked_at = Some(now);
            target.last_synced_at = Some(now);
            target.synced_source_size_bytes = Some(source_size_bytes);
            target.synced_source_file_count = Some(source_file_count);
            target.synced_source_modified_at = source_modified_at;
            target.synced_target_size_bytes = Some(target_size_bytes);
            target.synced_target_file_count = Some(target_file_count);
            target.synced_target_modified_at = target_modified_at;
            target.error = None;
        }
        let all_synced = targets.iter().all(|target| target.status == "synced");
        let targets_json = serde_json::to_string(&targets).map_err(|error| error.to_string())?;
        connection.execute("UPDATE projects SET targets_json=?2,last_sync_at=?3,status=?4,last_error=NULL,updated_at=?3 WHERE id=?1", params![project_id, targets_json, now, if all_synced { "synced" } else { "unknown" }]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn delete_project(&self, project_id: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|error| error.to_string())?;
        let affected = {
            let mut statement = connection
                .prepare(
                    "SELECT id,dataset_ids_json,model_ids_json FROM projects WHERE kind='project'",
                )
                .map_err(|error| error.to_string())?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|error| error.to_string())?
                .filter_map(Result::ok)
                .filter_map(|(id, dataset_json, model_json)| {
                    let mut dataset_ids: Vec<String> = serde_json::from_str(&dataset_json).ok()?;
                    let mut model_ids: Vec<String> = serde_json::from_str(&model_json).ok()?;
                    let previous_len = dataset_ids.len() + model_ids.len();
                    dataset_ids.retain(|dataset_id| dataset_id != project_id);
                    model_ids.retain(|model_id| model_id != project_id);
                    (dataset_ids.len() + model_ids.len() != previous_len).then_some((
                        id,
                        dataset_ids,
                        model_ids,
                    ))
                })
                .collect::<Vec<_>>()
        };
        for (id, dataset_ids, model_ids) in affected {
            connection.execute("UPDATE projects SET dataset_ids_json=?2,model_ids_json=?3,updated_at=unixepoch() WHERE id=?1", params![id, serde_json::to_string(&dataset_ids).map_err(|error| error.to_string())?, serde_json::to_string(&model_ids).map_err(|error| error.to_string())?]).map_err(|error| error.to_string())?;
        }
        connection
            .execute("DELETE FROM projects WHERE id=?1", [project_id])
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

fn blank_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    })
}

fn normalized_project_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "/" {
        "/".into()
    } else {
        trimmed.trim_end_matches('/').to_string()
    }
}

fn project_paths_overlap(left: &str, right: &str) -> bool {
    let left = normalized_project_path(left);
    let right = normalized_project_path(right);
    left == right
        || right.starts_with(&format!("{left}/"))
        || left.starts_with(&format!("{right}/"))
}

fn dangerous_sync_path(path: &str) -> bool {
    let normalized = path.trim().trim_end_matches('/');
    normalized.is_empty()
        || matches!(normalized, "/" | "~" | "$HOME" | "${HOME}" | "." | "..")
        || normalized.split('/').any(|component| component == "..")
}

const USAGE_COVERAGE_USER: &str = "__racktop_coverage__";

fn is_attributable_gpu_process(username: &str, command: &str) -> bool {
    const SYSTEM_USERS: &[&str] = &["root", "unknown", "gdm", "lightdm", "sddm"];
    const SERVICE_PATTERNS: &[&str] = &[
        "xorg",
        "xwayland",
        "gnome-shell",
        "nvidia-persistenced",
        "nvidia-powerd",
        "nvitop",
        "nvtop",
        ".vscode-server",
        "code-server",
        ".cursor-server",
        "cursor-server",
        "codex",
        "claude",
        "tailscale",
        "zerotier",
        "openvpn",
        "openconnect",
        "wireguard",
        "clash",
        "mihomo",
        "sing-box",
        "v2ray",
        "xray",
        "cloudflared",
    ];
    let username = username.trim().to_ascii_lowercase();
    let command = command.to_ascii_lowercase();
    !username.is_empty()
        && !SYSTEM_USERS.contains(&username.as_str())
        && !SERVICE_PATTERNS
            .iter()
            .any(|pattern| command.contains(pattern))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppSettings, GpuMetric, ProcessMetric, SystemMetric};

    #[test]
    fn deleting_records_and_finishing_remote_cleanup_queue_failed_key_reclaims_atomically() {
        for finish_remote in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let db_path = directory.path().join("reclaim.sqlite");
            let database = Database::open(&db_path).unwrap();
            let keys = directory.path().join("ssh-keys");
            std::fs::create_dir(&keys).unwrap();
            let key = keys.join(format!("{}.key", Uuid::new_v4()));
            let hop_key = keys.join(format!("{}.key", Uuid::new_v4()));
            std::fs::write(&key, b"server fixture").unwrap();
            std::fs::write(&hop_key, b"hop fixture").unwrap();
            let mut initial = draft("Delete recovery", 90);
            initial.auth_method = "privateKey".into();
            initial.identity_file = Some(key.to_string_lossy().into_owned());
            initial.ssh_hops = vec![SshHop {
                host: "jump.example".into(), port: 22, username: "test".into(),
                auth_method: "privateKey".into(), identity_file: Some(hop_key.to_string_lossy().into_owned()), credential_id: None,
            }];
            let server = database.save_server(initial).unwrap();
            if finish_remote {
                database.enqueue_remote_cleanup(&server, 0, "fixture", None).unwrap();
                database.delete_server_record(&server.id, false).unwrap();
                assert!(key.exists());
                assert!(hop_key.exists());
            }
            // Deterministic remove_file fault on all platforms, without relying
            // on the test runner's UID or modifying real user key permissions.
            std::fs::remove_file(&key).unwrap();
            std::fs::create_dir(&key).unwrap();
            if finish_remote { database.finish_remote_cleanup(&server.id, true).unwrap(); }
            else { database.delete_server(&server.id).unwrap(); }
            assert!(database.list_servers().unwrap().is_empty());
            assert!(database.list_remote_cleanup_tasks().unwrap().is_empty());
            let pending: i64 = database.connection.lock().unwrap().query_row(
                "SELECT COUNT(*) FROM credential_reclaim_queue", [], |row| row.get(0)).unwrap();
            assert_eq!(pending, 1);
            drop(database);
            std::fs::remove_dir(&key).unwrap();
            std::fs::write(&key, b"server fixture").unwrap();
            let reopened = Database::open(&db_path).unwrap();
            assert!(!key.exists());
            assert!(!hop_key.exists());
            let pending: i64 = reopened.connection.lock().unwrap().query_row(
                "SELECT COUNT(*) FROM credential_reclaim_queue", [], |row| row.get(0)).unwrap();
            assert_eq!(pending, 0);
        }
    }

    #[test]
    fn reclaim_queue_failure_rolls_back_server_and_remote_task_deletion() {
        for finish_remote in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let database = Database::open(&directory.path().join("rollback.sqlite")).unwrap();
            let mut initial = draft("Deletion rollback", 90);
            initial.identity_file = Some("/unmodified/user-owned-key".into());
            let server = database.save_server(initial).unwrap();
            if finish_remote {
                database.enqueue_remote_cleanup(&server, 0, "fixture", None).unwrap();
                database.delete_server_record(&server.id, false).unwrap();
            }
            database.connection.lock().unwrap().execute_batch(
                "CREATE TRIGGER fail_reclaim BEFORE INSERT ON credential_reclaim_queue BEGIN SELECT RAISE(ABORT,'fixture'); END;"
            ).unwrap();
            if finish_remote {
                assert!(database.finish_remote_cleanup(&server.id, true).is_err());
                assert_eq!(database.list_remote_cleanup_tasks().unwrap().len(), 1);
            } else {
                assert!(database.delete_server(&server.id).is_err());
                assert!(database.get_server(&server.id).is_ok());
            }
        }
    }

    #[test]
    fn mixed_usage_merge_and_database_import_keep_other_series_and_full_hours_once() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("mixed-usage.sqlite")).unwrap();
        let server = database.save_server(draft("Mixed usage", 90)).unwrap();
        let usage = crate::remote_history::merge_compatibility_usage(
            "v1|3600|GPU-a|alice|60|100|60\nv2|3600|GPU-b|bob|3600|900|3600\nv2|3600|GPU-a|alice|3600|700|3600\nv1|3660|GPU-a|carol|60|200|60\n"
        );
        assert_eq!(database.import_remote_usage(&server.id, &usage, 10800).unwrap(), 3);
        assert_eq!(database.import_remote_usage(&server.id, &usage, 10800).unwrap(), 0);
        let connection = database.connection.lock().unwrap();
        for (gpu, user, active) in [("GPU-b", "bob", 3600), ("GPU-a", "alice", 3600), ("GPU-a", "carol", 60)] {
            let total: i64 = connection.query_row(
                "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid=?2 AND username=?3",
                params![server.id, gpu, user], |row| row.get(0)).unwrap();
            assert_eq!(total, active);
        }
    }

    #[test]
    fn remote_usage_reconciles_repeated_minutes_and_later_full_rollups_across_syncs() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("usage-reconcile.sqlite")).unwrap();
        let server = database.save_server(draft("Usage reconciliation", 90)).unwrap();
        let point = |coverage: i64, bucket_seconds: i64, active_seconds: i64| UsagePoint {
            timestamp: 3_600,
            bucket_seconds,
            gpu_uuid: "GPU-a".into(),
            username: "alice".into(),
            active_seconds,
            memory_mb_seconds: active_seconds as f64 * 100.0,
            coverage_seconds: coverage,
        };
        let total = || {
            database.connection.lock().unwrap().query_row(
                "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-a' AND username='alice'",
                [&server.id], |row| row.get::<_, i64>(0),
            ).unwrap()
        };

        let full_hour = point(3_600, 3_600, 3_600);
        assert_eq!(database.import_remote_usage(&server.id, &[full_hour], 10_800).unwrap(), 1);
        assert_eq!(database.import_remote_usage(&server.id, &[point(60, 60, 60)], 10_800).unwrap(), 0);
        assert_eq!(total(), 3_600, "re-reading the final minute must not add it to the hour");
        database.connection.lock().unwrap().execute(
            "UPDATE usage_buckets SET active_seconds=active_seconds+60,memory_mb_seconds=memory_mb_seconds+6000,coverage_seconds=coverage_seconds+60 WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-a' AND username='alice'",
            [&server.id],
        ).unwrap();
        assert_eq!(database.import_remote_usage(&server.id, &[point(3_600, 3_600, 3_600)], 10_800).unwrap(), 0);
        assert_eq!(total(), 3_660, "a downgraded writer's aggregate must remain as a baseline");

        let mut other_draft = draft("Later rollup", 90);
        other_draft.host = "10.0.0.2".into();
        let other_server = database.save_server(other_draft).unwrap();
        assert_eq!(database.import_remote_usage(&other_server.id, &[point(60, 3_600, 60)], 10_800).unwrap(), 1);
        assert_eq!(database.import_remote_usage(&other_server.id, &[point(3_600, 3_600, 3_600)], 10_800).unwrap(), 1);
        let upgraded_total: i64 = database.connection.lock().unwrap().query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-a' AND username='alice'",
            [&other_server.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(upgraded_total, 3_600, "a fuller rollup must replace a partial contribution");
    }

    #[test]
    fn legacy_rebase_is_scoped_to_the_changed_gpu_user_series() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("series-rebase.sqlite")).unwrap();
        let server = database.save_server(draft("Series rebase", 90)).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let hour = hour_start(now - 7_200);
        let point = |timestamp, gpu: &str, user: &str, bucket_seconds, coverage, active| UsagePoint {
            timestamp, bucket_seconds, gpu_uuid: gpu.into(), username: user.into(),
            active_seconds: active, memory_mb_seconds: (active * 100) as f64,
            coverage_seconds: coverage,
        };
        let initial = [
            point(hour + 60, "GPU-a", "alice", 60, 60, 60),
            point(hour, "GPU-b", "bob", 3_600, 600, 600),
        ];
        assert_eq!(database.import_remote_usage(&server.id, &initial, now).unwrap(), 2);
        database.connection.lock().unwrap().execute(
            "UPDATE usage_buckets SET active_seconds=active_seconds+60,memory_mb_seconds=memory_mb_seconds+6000,coverage_seconds=coverage_seconds+60 WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid='GPU-b' AND username='bob'",
            params![server.id,hour],
        ).unwrap();

        let next_minute = point(hour + 120, "GPU-a", "alice", 60, 60, 60);
        database.import_remote_usage(&server.id, &[next_minute], now).unwrap();
        let connection = database.connection.lock().unwrap();
        let alice: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid='GPU-a' AND username='alice'",
            params![server.id,hour], |row| row.get(0),
        ).unwrap();
        let bob: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid='GPU-b' AND username='bob'",
            params![server.id,hour], |row| row.get(0),
        ).unwrap();
        assert_eq!(alice, 120, "untouched minute sources must keep accumulating");
        assert_eq!(bob, 660, "the changed series must retain the legacy-written aggregate");
        let alice_sources: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_sources WHERE server_id=?1 AND hour=?2 AND gpu_uuid='GPU-a' AND username='alice' AND kind=0",
            params![server.id,hour], |row| row.get(0),
        ).unwrap();
        assert_eq!(alice_sources, 2);
    }

    #[test]
    fn quarantining_foreign_minute_sources_cannot_resurrect_on_same_hour_reconcile() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("quarantine-usage.sqlite")).unwrap();
        let server = database.save_server(draft("Usage quarantine", 90)).unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let hour = hour_start(now - 7_200);
        let point = |timestamp, gpu: &str, user: &str| UsagePoint {
            timestamp, bucket_seconds: 60, gpu_uuid: gpu.into(), username: user.into(),
            active_seconds: 60, memory_mb_seconds: 6_000.0, coverage_seconds: 60,
        };
        database.import_remote_usage(&server.id, &[point(hour + 60, "GPU-foreign", "bob")], now).unwrap();
        let foreign = HashSet::from(["GPU-foreign".to_string()]);
        assert_eq!(database.quarantine_foreign_remote_history(&server.id, &foreign).unwrap(), 1);
        database.import_remote_usage(&server.id, &[point(hour + 120, "GPU-own", "alice")], now).unwrap();
        assert_eq!(database.quarantine_foreign_remote_history(&server.id, &foreign).unwrap(), 0);

        let connection = database.connection.lock().unwrap();
        let foreign_rows: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_buckets WHERE server_id=?1 AND gpu_uuid='GPU-foreign'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        let foreign_sources: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_sources WHERE server_id=?1 AND hour=?2 AND gpu_uuid='GPU-foreign'",
            params![server.id,hour], |row| row.get(0),
        ).unwrap();
        let own_total: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=?2 AND gpu_uuid='GPU-own' AND username='alice'",
            params![server.id,hour], |row| row.get(0),
        ).unwrap();
        let integrity: String = connection.query_row("PRAGMA integrity_check", [], |row| row.get(0)).unwrap();
        assert_eq!(foreign_rows, 0);
        assert_eq!(foreign_sources, 0);
        assert_eq!(own_total, 60);
        assert_eq!(integrity, "ok");
    }

    #[test]
    fn same_remote_minute_can_gain_additional_gpu_and_user_series_on_later_sync() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("late-series.sqlite")).unwrap();
        let server = database.save_server(draft("Late minute series", 90)).unwrap();
        let minute = 3_660;
        let point = |gpu: &str, user: &str| UsagePoint {
            timestamp: minute, bucket_seconds: 60, gpu_uuid: gpu.into(), username: user.into(),
            active_seconds: 60, memory_mb_seconds: 6_000.0, coverage_seconds: 60,
        };
        assert_eq!(database.import_remote_usage(&server.id, &[point("GPU-a", "alice")], 10_800).unwrap(), 1);
        // Simulate the server-wide false marker left by the previous PR build.
        database.connection.lock().unwrap().execute(
            "INSERT INTO usage_legacy_minutes(server_id,timestamp) VALUES(?1,?2)",
            params![server.id,minute],
        ).unwrap();
        assert_eq!(database.import_remote_usage(&server.id, &[
            point("GPU-a", "alice"),
            point("GPU-a", "bob"),
            point("GPU-b", "carol"),
        ], 10_800).unwrap(), 2);

        let connection = database.connection.lock().unwrap();
        let total: i64 = connection.query_row(
            "SELECT SUM(active_seconds) FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND username<>'__racktop_coverage__'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        let series_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_sources WHERE server_id=?1 AND hour=3600 AND kind=0",
            [&server.id], |row| row.get(0),
        ).unwrap();
        let false_markers: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_legacy_minute_sources WHERE server_id=?1",
            [&server.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(total, 180);
        assert_eq!(series_count, 3);
        assert_eq!(false_markers, 0);
    }

    #[test]
    fn stale_server_wide_marker_is_not_assigned_to_unrelated_legacy_series() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("stale-marker.sqlite")).unwrap();
        let server = database.save_server(draft("Stale marker", 90)).unwrap();
        let minute = 3_660;
        let point = |gpu: &str, user: &str| UsagePoint {
            timestamp: minute, bucket_seconds: 60, gpu_uuid: gpu.into(), username: user.into(),
            active_seconds: 60, memory_mb_seconds: 6_000.0, coverage_seconds: 60,
        };
        database.import_remote_usage(&server.id, &[point("GPU-a", "alice")], 10_800).unwrap();
        {
            let connection = database.connection.lock().unwrap();
            connection.execute(
                "INSERT INTO usage_legacy_minutes(server_id,timestamp) VALUES(?1,?2)",
                params![server.id,minute],
            ).unwrap();
            connection.execute(
                "INSERT INTO usage_sources(server_id,timestamp,hour,gpu_uuid,username,kind,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,3600,3600,'GPU-b','bob',4,30,3000,60)",
                [&server.id],
            ).unwrap();
            connection.execute(
                "INSERT INTO usage_buckets(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,3600,'GPU-b','bob',30,3000,60)",
                [&server.id],
            ).unwrap();
            connection.execute(
                "INSERT INTO usage_reconciled(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,3600,'GPU-b','bob',30,3000,60)",
                [&server.id],
            ).unwrap();
        }
        database.import_remote_usage(&server.id, &[point("GPU-c", "carol")], 10_800).unwrap();
        let connection = database.connection.lock().unwrap();
        let carol: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-c' AND username='carol'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        let false_marker_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM usage_legacy_minute_sources WHERE server_id=?1 AND gpu_uuid<>'GPU-a'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(carol, 60);
        assert_eq!(false_marker_count, 0);
    }

    #[test]
    fn later_complete_minute_series_replace_partial_hour_candidate() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("late-hour-completion.sqlite")).unwrap();
        let server = database.save_server(draft("Late hour completion", 90)).unwrap();
        let point = |timestamp, bucket_seconds, gpu: &str, user: &str, coverage, active| UsagePoint {
            timestamp, bucket_seconds, gpu_uuid: gpu.into(), username: user.into(),
            active_seconds: active, memory_mb_seconds: (active * 100) as f64,
            coverage_seconds: coverage,
        };
        let first = [
            point(3_600, 3_600, "GPU-a", "alice", 120, 120),
            point(3_660, 60, "GPU-b", "bob", 60, 60),
        ];
        assert_eq!(database.import_remote_usage(&server.id, &first, 10_800).unwrap(), 2);
        let completion = [
            point(3_660, 60, "GPU-a", "alice", 60, 60),
            point(3_720, 60, "GPU-a", "alice", 60, 60),
            point(3_780, 60, "GPU-a", "alice", 60, 60),
        ];
        assert_eq!(database.import_remote_usage(&server.id, &completion, 10_800).unwrap(), 1);

        let connection = database.connection.lock().unwrap();
        let alice: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-a' AND username='alice'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        let bob: i64 = connection.query_row(
            "SELECT active_seconds FROM usage_buckets WHERE server_id=?1 AND timestamp=3600 AND gpu_uuid='GPU-b' AND username='bob'",
            [&server.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(alice, 180);
        assert_eq!(bob, 60, "the existing other-series minute must be preserved");
    }

    #[test]
    fn first_upgrade_detects_a_legacy_route_edit_from_before_guard_installation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pre-guard.sqlite");
        let database = Database::open(&path).unwrap();
        let mut initial = draft("Previous dev route", 90);
        initial.proxy_jump = Some("test@old.example:22".into());
        initial.ssh_hops = vec![SshHop {
            host: "old.example".into(), port: 22, username: "test".into(),
            auth_method: "sshAgent".into(), identity_file: None, credential_id: None,
        }];
        let server = database.save_server(initial).unwrap();
        drop(database);
        let previous = Connection::open(&path).unwrap();
        previous.execute_batch("DROP TRIGGER invalidate_legacy_ssh_route; DELETE FROM storage_migrations WHERE key='legacy-route-guard-v1';").unwrap();
        previous.execute("UPDATE servers SET proxy_jump='replacement.example' WHERE id=?1", [&server.id]).unwrap();
        let upgraded = Database::open(&path).unwrap();
        let edited = upgraded.get_server(&server.id).unwrap();
        assert!(edited.ssh_hops.is_empty());
        assert_eq!(edited.proxy_jump.as_deref(), Some("replacement.example"));
        drop(upgraded);
        assert!(Database::open(&path).unwrap().get_server(&server.id).unwrap().ssh_hops.is_empty());
    }

    #[test]
    fn downgrade_edit_invalidates_hops_without_discarding_metadata_or_other_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("downgrade.sqlite");
        let database = Database::open(&path).unwrap();
        let mut initial = draft("Route", 90);
        initial.proxy_jump = Some("old-jump.example".into());
        initial.ssh_hops = vec![SshHop {
            host: "old-jump.example".into(), port: 22, username: "test".into(),
            auth_method: "sshAgent".into(), identity_file: None, credential_id: None,
        }];
        let server = database.save_server(initial).unwrap();
        assert_eq!(database.get_server(&server.id).unwrap().ssh_hops.len(), 1);
        // An old binary knows only the original columns, retaining new ones.
        let old = Connection::open(&path).unwrap();
        old.execute("UPDATE servers SET proxy_jump='new-jump.example' WHERE id=?1", [&server.id]).unwrap();
        drop(database);
        let upgraded = Database::open(&path).unwrap();
        let edited = upgraded.get_server(&server.id).unwrap();
        assert_eq!(edited.proxy_jump.as_deref(), Some("new-jump.example"));
        assert!(edited.ssh_hops.is_empty());
        let raw: String = old.query_row("SELECT ssh_hops_json FROM servers WHERE id=?1", [&server.id], |row| row.get(0)).unwrap();
        assert!(raw.contains("old-jump.example"));
        let mut new_edit = draft("Route after upgrade", 90);
        new_edit.id = Some(server.id.clone());
        new_edit.proxy_jump = Some("new-jump.example".into());
        new_edit.ssh_hops = vec![SshHop {
            host: "new-jump.example".into(), port: 22, username: "test".into(),
            auth_method: "sshAgent".into(), identity_file: None, credential_id: None,
        }];
        upgraded.save_server(new_edit).unwrap();
        assert_eq!(upgraded.get_server(&server.id).unwrap().ssh_hops[0].host, "new-jump.example");
        let integrity: String = old.query_row("PRAGMA integrity_check", [], |row| row.get(0)).unwrap();
        assert_eq!(integrity, "ok");
    }

    #[test]
    fn app_notification_preference_persists_across_database_reads() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("settings.sqlite")).unwrap();
        let mut settings = AppSettings::default();
        settings.idle_notifications_enabled = false;

        database.save_settings(&settings).unwrap();
        let restored = database.get_settings().unwrap();

        assert!(!restored.idle_notifications_enabled);
    }

    #[test]
    fn server_edit_succeeds_when_key_reclaim_fails_and_retries_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let db_path = directory.path().join("credentials.sqlite");
        let database = Database::open(&db_path).unwrap();
        let key_dir = directory.path().join("ssh-keys");
        std::fs::create_dir_all(&key_dir).unwrap();
        let key_path = key_dir.join(format!("{}.key", Uuid::new_v4()));
        std::fs::write(&key_path, b"old key").unwrap();
        let mut initial = draft("Before", 30);
        initial.identity_file = Some(key_path.to_string_lossy().into_owned());
        initial.auth_method = "privateKey".into();
        let saved = database.save_server(initial).unwrap();

        std::fs::remove_file(&key_path).unwrap();
        std::fs::create_dir(&key_path).unwrap();
        let mut edit = draft("After", 30);
        edit.id = Some(saved.id.clone());
        let updated = database.save_server(edit).unwrap();
        assert_eq!(updated.name, "After");
        let queued: i64 = database.connection.lock().unwrap()
            .query_row("SELECT COUNT(*) FROM credential_reclaim_queue", [], |row| row.get(0)).unwrap();
        assert_eq!(queued, 1);

        std::fs::remove_dir(&key_path).unwrap();
        drop(database);
        let reopened = Database::open(&db_path).unwrap();
        let queued: i64 = reopened.connection.lock().unwrap()
            .query_row("SELECT COUNT(*) FROM credential_reclaim_queue", [], |row| row.get(0)).unwrap();
        assert_eq!(queued, 0);
        assert_eq!(reopened.get_server(&saved.id).unwrap().name, "After");
    }

    fn draft(name: &str, retention_days: u32) -> ServerDraft {
        ServerDraft {
            id: None,
            name: name.into(),
            location: None,
            host: "10.0.0.1".into(),
            port: 22,
            username: "test".into(),
            ssh_alias: None,
            identity_file: None,
            proxy_jump: None, ssh_hops: Vec::new(),
            tags: vec!["lab".into()],
            sampling_interval_seconds: 2,
            history_retention_days: retention_days,
            remote_history_enabled: false,
            auth_method: "sshAgent".into(),
            password: None,
            save_password: false,
        }
    }

    #[test]
    fn server_notification_settings_default_and_normalize_per_server() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::open(&directory.path().join("notifications.sqlite")).unwrap();
        let server = database.save_server(draft("Notifications", 30)).unwrap();

        let defaults = database.list_server_notification_settings().unwrap();
        assert_eq!(
            defaults,
            vec![ServerNotificationSettings {
                server_id: server.id.clone(),
                mode: "all".into(),
                task: true,
                zombie: true,
                memory: true,
                system: true,
            }]
        );

        let off = database
            .save_server_notification_settings(ServerNotificationSettings {
                server_id: server.id.clone(),
                mode: "off".into(),
                task: true,
                zombie: true,
                memory: true,
                system: true,
            })
            .unwrap();
        assert!(!off.task && !off.zombie && !off.memory && !off.system);

        let partial = database
            .save_server_notification_settings(ServerNotificationSettings {
                server_id: server.id.clone(),
                mode: "partial".into(),
                task: true,
                zombie: false,
                memory: true,
                system: false,
            })
            .unwrap();
        assert_eq!(partial.mode, "partial");

        let all = database
            .save_server_notification_settings(ServerNotificationSettings {
                server_id: server.id.clone(),
                mode: "partial".into(),
                task: true,
                zombie: true,
                memory: true,
                system: true,
            })
            .unwrap();
        assert_eq!(all.mode, "all");

        let empty = database.save_server_notification_settings(ServerNotificationSettings {
            server_id: server.id,
            mode: "partial".into(),
            task: false,
            zombie: false,
            memory: false,
            system: false,
        });
        assert_eq!(empty.unwrap_err(), "部分通知至少保留一项");
    }

    fn snapshot(server_id: &str, timestamp: i64) -> Snapshot {
        Snapshot {
            server_id: server_id.into(),
            hostname: "gpu-test".into(),
            username: "test".into(),
            os_id: "ubuntu".into(),
            os_name: "Ubuntu".into(),
            timestamp,
            status: "online".into(),
            accelerator_vendor: "nvidia".into(),
            system: SystemMetric {
                cpu_model: "Test CPU".into(),
                memory_total_bytes: 1024,
                ..Default::default()
            },
            gpus: Vec::new(),
            disks: Vec::new(),
            processes: Vec::new(),
            cpu_processes: Vec::new(),
            processes_sampled: true,
            nvidia_smi: "available".into(),
            nvidia_message: None,
        }
    }

    #[test]
    fn telemetry_ranges_survive_storage_and_reaggregation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry.sqlite");
        let db = Database::open(&path).unwrap();
        let server = db.save_server(draft("Telemetry", 30)).unwrap();
        let mut bucket = TrendHistoryBucket::default();
        for (temperature, power, fan) in [
            (40.0, 120.0, Some(20.0)),
            (80.0, 450.0, Some(70.0)),
            (60.0, 330.0, None),
        ] {
            let mut sample = snapshot(&server.id, 1_000_000);
            sample.gpus.push(GpuMetric {
                uuid: "GPU-a".into(),
                temperature_celsius: temperature,
                power_watts: power,
                fan_speed_percent: fan,
                ..Default::default()
            });
            add_trend_sample(
                &mut bucket,
                0.0,
                0.0,
                0.0,
                "{}",
                "{}",
                &serde_json::to_string(&sample).unwrap(),
            );
        }
        insert_compacted_trend(&db.connection.lock().unwrap(), &server.id, 999_600, &bucket)
            .unwrap();
        drop(db);
        let db = Database::open(&path).unwrap();
        for points in [
            db.get_history(&server.id, 0).unwrap(),
            db.get_compacted_history(&server.id, 0, 3600).unwrap(),
        ] {
            let point = &points[0];
            let ranges = &point.telemetry_ranges;
            assert_eq!(point.gpu_temperatures_celsius["GPU-a"], 60.0);
            assert_eq!(point.gpu_power_watts["GPU-a"], 300.0);
            assert_eq!(point.gpu_fan_speeds_percent["GPU-a"], Some(45.0));
            assert_eq!(ranges.gpu_temperature_mins["GPU-a"], 40.0);
            assert_eq!(ranges.gpu_temperature_maxes["GPU-a"], 80.0);
            assert_eq!(ranges.gpu_power_mins["GPU-a"], 120.0);
            assert_eq!(ranges.gpu_power_maxes["GPU-a"], 450.0);
            assert_eq!(ranges.gpu_fan_mins["GPU-a"], 20.0);
            assert_eq!(ranges.gpu_fan_maxes["GPU-a"], 70.0);
            let json = serde_json::to_value(point).unwrap();
            assert_eq!(json["gpuPowerMaxes"]["GPU-a"], 450.0);
        }
        let mut extra = snapshot(&server.id, 999_660);
        extra.gpus.push(GpuMetric {
            uuid: "GPU-a".into(),
            temperature_celsius: 60.0,
            power_watts: 300.0,
            fan_speed_percent: Some(90.0),
            ..Default::default()
        });
        db.save_snapshot(&extra).unwrap();
        let points = db.get_compacted_history(&server.id, 0, 3600).unwrap();
        assert_eq!(points[0].gpu_fan_speeds_percent["GPU-a"], Some(60.0));
        assert_eq!(points[0].telemetry_ranges.gpu_fan_maxes["GPU-a"], 90.0);
    }

    #[test]
    fn legacy_telemetry_averages_do_not_create_false_ranges() {
        let mut sample = snapshot("test", 0);
        sample.gpus.push(GpuMetric {
            uuid: "GPU-a".into(),
            temperature_celsius: 50.0,
            power_watts: 300.0,
            fan_speed_percent: None,
            ..Default::default()
        });
        let raw = serde_json::to_string(&sample).unwrap();
        let legacy = r#"{"historyRangeVersion":1,"sampleCount":10,"gpuTemperatures":{"GPU-a":60},"gpuPower":{"GPU-a":250}}"#;
        for payloads in [[raw.as_str(), legacy], [legacy, raw.as_str()]] {
            let mut bucket = TrendHistoryBucket::default();
            for payload in payloads {
                add_trend_sample(&mut bucket, 0.0, 0.0, 0.0, "{}", "{}", payload);
            }
            let point = trend_history_point(0, bucket);
            assert!(point.telemetry_ranges.gpu_temperature_mins.is_empty());
            assert!(point.telemetry_ranges.gpu_power_maxes.is_empty());
            assert!(point.telemetry_ranges.gpu_fan_mins.is_empty());
            assert!(point.gpu_fan_speeds_percent.is_empty());
        }
    }

    #[test]
    fn reports_sqlite_database_and_sidecar_storage_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("size.sqlite");
        let db = Database::open(&path).unwrap();
        db.save_server(draft("Size", 90)).unwrap();
        let expected = [
            path.clone(),
            PathBuf::from(format!("{}-wal", path.display())),
            PathBuf::from(format!("{}-shm", path.display())),
        ]
        .iter()
        .filter_map(|file| std::fs::metadata(file).ok())
        .map(|metadata| metadata.len())
        .sum::<u64>();
        assert!(expected > 0);
        assert_eq!(db.storage_size_bytes(), expected);
    }

    fn gpu_process(
        gpu_uuid: &str,
        username: &str,
        command: &str,
        memory_used_mb: f64,
    ) -> ProcessMetric {
        ProcessMetric {
            gpu_uuid: gpu_uuid.into(),
            gpu_index: 0,
            pid: 100,
            parent_pid: 1,
            username: username.into(),
            command: command.into(),
            memory_used_mb,
            sm_utilization: None,
            cpu_percent: 1.0,
            elapsed: "00:01".into(),
            is_current_user: true,
            is_group_leader: true,
        }
    }

    #[test]
    fn stores_only_anonymous_other_user_gpu_occupancy_in_history() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("occupancy.sqlite")).unwrap();
        let server = db.save_server(draft("Occupancy", 30)).unwrap();
        let mut sample = snapshot(&server.id, 10_000);
        sample.gpus = vec![GpuMetric {
            index: 0,
            name: "GPU 0".into(),
            uuid: "GPU-a".into(),
            utilization: 0.0,
            memory_utilization: 0.0,
            memory_used_mb: 2_000.0,
            memory_total_mb: 40_000.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        }];
        sample.processes = vec![ProcessMetric {
            is_current_user: false,
            ..gpu_process("GPU-a", "alice", "python train.py", 2_000.0)
        }];
        db.save_snapshot(&sample).unwrap();

        let history = db.get_history(&server.id, 0).unwrap();
        assert_eq!(
            history[0].gpu_other_user_occupancies.get("GPU-a"),
            Some(&true)
        );
        let stored: String = db
            .connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT gpu_other_user_occupancy_json FROM snapshots",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, r#"{"GPU-a":true}"#);
        assert!(!stored.contains("alice"));
        assert!(!stored.contains("python"));
    }

    #[test]
    fn restores_only_the_latest_snapshot_for_each_server() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("latest-snapshots.sqlite")).unwrap();
        let first_server = db.save_server(draft("First", 30)).unwrap();
        let second_server = db
            .save_server(ServerDraft {
                host: "10.0.0.2".into(),
                ..draft("Second", 30)
            })
            .unwrap();
        db.save_snapshot(&snapshot(&first_server.id, 1_000))
            .unwrap();
        db.save_snapshot(&snapshot(&first_server.id, 2_000))
            .unwrap();
        db.save_snapshot(&snapshot(&second_server.id, 1_500))
            .unwrap();

        let restored = db.list_latest_snapshots().unwrap();

        assert_eq!(restored.len(), 2);
        assert_eq!(
            restored
                .iter()
                .find(|item| item.server_id == first_server.id)
                .unwrap()
                .timestamp,
            2_000
        );
        assert_eq!(
            restored
                .iter()
                .find(|item| item.server_id == second_server.id)
                .unwrap()
                .timestamp,
            1_500
        );
    }

    #[test]
    fn backfills_anonymous_occupancy_from_recent_legacy_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-occupancy.sqlite");
        let server_id = {
            let db = Database::open(&path).unwrap();
            let server = db.save_server(draft("Legacy occupancy", 30)).unwrap();
            let mut sample = snapshot(&server.id, 10_000);
            sample.gpus = vec![GpuMetric {
                index: 0,
                name: "GPU 0".into(),
                uuid: "GPU-a".into(),
                utilization: 0.0,
                memory_utilization: 0.0,
                memory_used_mb: 2_000.0,
                memory_total_mb: 40_000.0,
                temperature_celsius: 40.0,
                power_watts: 80.0,
                power_limit_watts: None,
                ..Default::default()
            }];
            sample.processes = vec![ProcessMetric {
                is_current_user: false,
                ..gpu_process("GPU-a", "alice", "python train.py", 2_000.0)
            }];
            db.save_snapshot(&sample).unwrap();
            db.connection
                .lock()
                .unwrap()
                .execute(
                    "ALTER TABLE snapshots DROP COLUMN gpu_other_user_occupancy_json",
                    [],
                )
                .unwrap();
            server.id
        };

        let reopened = Database::open(&path).unwrap();
        let history = reopened.get_history(&server_id, 0).unwrap();
        assert_eq!(
            history[0].gpu_other_user_occupancies.get("GPU-a"),
            Some(&true)
        );
    }

    #[test]
    fn server_round_trip_does_not_store_password() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let saved = db
            .save_server(ServerDraft {
                location: Some("Lab 301 / Rack R2".into()),
                sampling_interval_seconds: 1,
                password: Some("secret".into()),
                ..draft("GPU", 30)
            })
            .unwrap();
        assert_eq!(saved.sampling_interval_seconds, 2);
        assert_eq!(saved.location.as_deref(), Some("Lab 301 / Rack R2"));
        assert_eq!(db.list_servers().unwrap().len(), 1);
    }

    #[test]
    fn new_password_server_requires_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let result = db.save_server(ServerDraft {
            auth_method: "password".into(),
            password: None,
            ..draft("Password", 30)
        });

        assert_eq!(result.unwrap_err(), "使用密码认证时必须输入 SSH 密码");
        assert!(db.list_servers().unwrap().is_empty());
    }

    #[test]
    fn unsaved_password_does_not_read_the_keychain_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let db = Database::open(&path).unwrap();
        let saved = db
            .save_server(ServerDraft {
                auth_method: "password".into(),
                password: Some("session-only".into()),
                save_password: false,
                ..draft("Password", 30)
            })
            .unwrap();
        drop(db);

        let reopened = Database::open(&path).unwrap();
        assert_eq!(
            reopened.credential_storage_state(&saved.id).unwrap(),
            "none"
        );
        assert_eq!(reopened.get_password(&saved.id, false).unwrap(), None);
    }

    #[test]
    fn denied_keychain_access_requires_manual_reconnect() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let saved = db.save_server(draft("Password", 30)).unwrap();
        db.set_credential_storage_state(&saved.id, "denied")
            .unwrap();

        assert_eq!(
            db.get_password(&saved.id, false).unwrap_err(),
            "系统钥匙串访问已被拒绝；请在服务器详情页手动重新连接"
        );
    }

    #[test]
    fn server_order_can_be_rearranged_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let first = db.save_server(draft("first", 30)).unwrap();
        let second = db
            .save_server(ServerDraft {
                port: 2222,
                ..draft("second", 30)
            })
            .unwrap();
        db.reorder_servers(&[second.id.clone(), first.id.clone()])
            .unwrap();
        let ordered = db.list_servers().unwrap();
        assert_eq!(
            ordered
                .iter()
                .map(|server| server.id.as_str())
                .collect::<Vec<_>>(),
            vec![second.id, first.id]
        );
        assert_eq!(ordered[0].sort_order, 0);
        assert_eq!(ordered[1].sort_order, 1);
    }

    #[test]
    fn retention_cleanup_is_scoped_to_the_sampled_server() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let short = db.save_server(draft("short", 1)).unwrap();
        let long = db
            .save_server(ServerDraft {
                port: 2222,
                ..draft("long", 30)
            })
            .unwrap();
        let old_timestamp = 1_000_000;

        db.save_snapshot(&snapshot(&short.id, old_timestamp))
            .unwrap();
        db.save_snapshot(&snapshot(&long.id, old_timestamp))
            .unwrap();
        db.save_snapshot(&snapshot(&short.id, old_timestamp + 2 * 86_400))
            .unwrap();

        let short_history = db.get_history(&short.id, 0).unwrap();
        let long_history = db.get_history(&long.id, 0).unwrap();
        assert_eq!(short_history.len(), 2);
        assert_eq!(long_history.len(), 1);
        assert_eq!(long_history[0].timestamp, old_timestamp);
        let short_heatmap = db.get_history_heatmap(&short.id, 0, 0, &[]).unwrap();
        let long_heatmap = db.get_history_heatmap(&long.id, 0, 0, &[]).unwrap();
        assert_eq!(short_heatmap.len(), 1);
        assert_eq!(long_heatmap.len(), 1);
    }

    #[test]
    fn retention_is_never_saved_below_one_day() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let saved = db.save_server(draft("GPU", 0)).unwrap();
        assert_eq!(saved.history_retention_days, 1);
    }

    #[test]
    fn aggregates_cpu_and_gpu_history_into_local_three_hour_buckets() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Heatmap", 30)).unwrap();
        let mut first = snapshot(&server.id, 21_600 + 300);
        first.system.cpu_utilization = 20.0;
        first.system.memory_used_bytes = 256;
        first.gpus.push(GpuMetric {
            index: 0,
            name: "NVIDIA Test".into(),
            uuid: "GPU-heatmap".into(),
            utilization: 40.0,
            memory_utilization: 0.0,
            memory_used_mb: 10_240.0,
            memory_total_mb: 40_960.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        });
        let mut second = snapshot(&server.id, 21_600 + 7_200);
        second.system.cpu_utilization = 60.0;
        second.system.memory_used_bytes = 768;
        second.gpus.push(GpuMetric {
            index: 0,
            name: "NVIDIA Test".into(),
            uuid: "GPU-heatmap".into(),
            utilization: 80.0,
            memory_utilization: 0.0,
            memory_used_mb: 30_720.0,
            memory_total_mb: 40_960.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        });
        db.save_snapshot(&first).unwrap();
        db.save_snapshot(&second).unwrap();

        let buckets = db
            .get_history_heatmap(&server.id, 0, 0, &["GPU-heatmap".into()])
            .unwrap();
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].timestamp, 21_600);
        assert_eq!(buckets[0].sample_count, 2);
        assert_eq!(buckets[0].cpu_utilization, 40.0);
        assert_eq!(buckets[0].memory_utilization, 50.0);
        assert_eq!(buckets[0].gpu_utilizations.get("GPU-heatmap"), Some(&60.0));
        assert_eq!(
            buckets[0].gpu_memory_utilizations.get("GPU-heatmap"),
            Some(&50.0)
        );
    }

    #[test]
    fn replacing_a_snapshot_updates_the_hourly_bucket_without_double_counting() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Replace", 30)).unwrap();
        let mut sample = snapshot(&server.id, 21_900);
        sample.system.cpu_utilization = 20.0;
        sample.gpus.push(GpuMetric {
            index: 0,
            name: "NVIDIA Test".into(),
            uuid: "GPU-replace".into(),
            utilization: 25.0,
            memory_utilization: 0.0,
            memory_used_mb: 10_240.0,
            memory_total_mb: 40_960.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        });
        db.save_snapshot(&sample).unwrap();
        sample.system.cpu_utilization = 80.0;
        sample.gpus[0].utilization = 75.0;
        sample.gpus[0].memory_used_mb = 30_720.0;
        db.save_snapshot(&sample).unwrap();

        let buckets = db
            .get_history_heatmap(&server.id, 0, 0, &["GPU-replace".into()])
            .unwrap();
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].sample_count, 1);
        assert_eq!(buckets[0].cpu_utilization, 80.0);
        assert_eq!(buckets[0].gpu_utilizations.get("GPU-replace"), Some(&75.0));
        assert_eq!(
            buckets[0].gpu_memory_utilizations.get("GPU-replace"),
            Some(&75.0)
        );
    }

    #[test]
    fn compaction_catches_disconnected_intervals_singletons_and_preserves_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Gap repair", 90)).unwrap();
        for (timestamp, value) in [(60_010, 10.0), (60_020, 90.0), (61_200, 42.0)] {
            let mut sample = snapshot(&server.id, timestamp);
            sample.system.cpu_utilization = value;
            db.save_snapshot(&sample).unwrap();
        }
        // No samples arrived while multiple buckets crossed the 3-hour cutoff.
        db.save_snapshot(&snapshot(&server.id, 90_000)).unwrap();
        let history = db.get_history(&server.id, 0).unwrap();
        assert_eq!(history.len(), 3);
        let first = history
            .iter()
            .find(|point| point.timestamp == 60_000)
            .unwrap();
        assert!(first.is_compacted);
        assert_eq!(
            (first.cpu_utilization, first.cpu_min, first.cpu_max),
            (50.0, 10.0, 90.0)
        );
        let singleton = history
            .iter()
            .find(|point| point.timestamp == 61_200)
            .unwrap();
        assert!(singleton.is_compacted);
        assert_eq!(
            (
                singleton.cpu_utilization,
                singleton.cpu_min,
                singleton.cpu_max
            ),
            (42.0, 42.0, 42.0)
        );
        let before: String = db
            .connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT payload_json FROM snapshots WHERE server_id=?1 AND timestamp=60000",
                [&server.id],
                |row| row.get(0),
            )
            .unwrap();
        db.save_snapshot(&snapshot(&server.id, 90_002)).unwrap();
        let after: String = db
            .connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT payload_json FROM snapshots WHERE server_id=?1 AND timestamp=60000",
                [&server.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn legacy_cleanup_keeps_unexpired_buckets_and_drops_only_an_empty_table() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE history_trend_buckets(timestamp INTEGER,bucket_seconds INTEGER,payload_json TEXT); CREATE INDEX idx_legacy ON history_trend_buckets(timestamp);").unwrap();
        let now = 1_000_000;
        for timestamp in [
            now - TREND_HISTORY_SECONDS - 600,
            now - TREND_HISTORY_SECONDS,
            now,
        ] {
            connection
                .execute(
                    "INSERT INTO history_trend_buckets VALUES(?1,600,'preserved')",
                    [timestamp],
                )
                .unwrap();
        }
        let transaction = connection.transaction().unwrap();
        assert!(retire_expired_legacy_trends(&transaction, now).unwrap());
        transaction.commit().unwrap();
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM history_trend_buckets", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 2);
        assert!(!retire_expired_legacy_trends(&connection, now).unwrap());
        assert!(
            retire_expired_legacy_trends(&connection, now + TREND_HISTORY_SECONDS + 600).unwrap()
        );
        let count: i64 = connection.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('history_trend_buckets','idx_legacy')", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn reclamation_returns_when_another_connection_is_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let db = Database::open(&path).unwrap();
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE;").unwrap();
        assert!(db.reclaim_storage_space().is_err());
        writer.execute_batch("ROLLBACK;").unwrap();
        assert!(database_integrity_ok(&writer));
        db.reclaim_storage_space().unwrap();
    }

    #[test]
    fn reclamation_does_not_wait_for_the_shared_connection_mutex() {
        let dir = tempfile::tempdir().unwrap();
        let db = std::sync::Arc::new(Database::open(&dir.path().join("test.sqlite")).unwrap());
        let guard = db.connection.lock().unwrap();
        db.set_maintenance(true);
        assert!(db.is_maintenance());
        let worker = db.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || { tx.send(worker.reclaim_storage_space()).unwrap(); });
        let result = rx.recv_timeout(std::time::Duration::from_secs(5));
        drop(guard);
        thread.join().unwrap();
        result.expect("reclamation waited for the shared mutex").unwrap();
        db.set_maintenance(false);
        assert!(!db.is_maintenance());
    }

    #[test]
    fn startup_repairs_previously_migrated_history_and_reclaims_legacy_disk_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let server_id;
        {
            let db = Database::open(&path).unwrap();
            server_id = db.save_server(draft("Existing database", 90)).unwrap().id;
            db.save_snapshot(&snapshot(&server_id, 90_000)).unwrap();
            let connection = db.connection.lock().unwrap();
            // Simulate records left by the old implementation, not the fixed saver.
            connection.execute("INSERT INTO snapshots(server_id,timestamp,cpu_utilization,memory_utilization,gpu_json,payload_json) VALUES(?1,60010,10,0,'{}',?2)", params![server_id, serde_json::to_string(&snapshot(&server_id, 60_010)).unwrap()]).unwrap();
            connection.execute_batch("DELETE FROM storage_migrations WHERE key='snapshot-tier-gap-repair-v1'; INSERT OR IGNORE INTO storage_migrations VALUES('snapshot-tier-v2',0); CREATE TABLE history_trend_buckets(timestamp INTEGER,bucket_seconds INTEGER,payload_json TEXT); INSERT INTO history_trend_buckets VALUES(0,600,zeroblob(4194304)); PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        }
        let before = std::fs::metadata(&path).unwrap().len();
        {
            let db = Database::open(&path).unwrap();
            let history = db.get_history(&server_id, 0).unwrap();
            assert_eq!(history.len(), 2);
            assert!(history[0].is_compacted);
            assert!(!history[1].is_compacted);
            let connection = db.connection.lock().unwrap();
            let legacy: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='history_trend_buckets')",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!legacy);
        }
        {
            let db = Database::open(&path).unwrap();
            db.reclaim_storage_space().unwrap();
        }
        assert!(std::fs::metadata(&path).unwrap().len() < before / 2);
        let reopened = Database::open(&path).unwrap();
        assert_eq!(reopened.get_history(&server_id, 0).unwrap().len(), 2);
    }

    #[test]
    #[ignore = "requires an explicitly prepared database copy, never the live database"]
    fn repair_real_database_copy() {
        let path = std::env::var("RACKTOP_STORAGE_TEST_COPY")
            .expect("set RACKTOP_STORAGE_TEST_COPY to a disposable database copy");
        assert!(path.starts_with("/private/tmp/racktop-storage-"));
        let db = Database::open(Path::new(&path)).unwrap();
        let connection = db.connection.lock().unwrap();
        let integrity: String = connection
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");
        let legacy: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='history_trend_buckets')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!legacy);
        let missed: i64 = connection.query_row("SELECT COUNT(*) FROM snapshots s WHERE timestamp < (SELECT MAX(timestamp) FROM snapshots WHERE server_id=s.server_id) - 11400 AND COALESCE(json_extract(payload_json,'$.historyRangeVersion'),0) <> 1", [], |row| row.get(0)).unwrap();
        assert_eq!(missed, 0);
        println!("Repaired database copy: {} bytes", db.storage_size_bytes());
    }

    #[test]
    fn keeps_three_hours_raw_then_compacts_older_trends_and_preserves_peaks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let server_id = {
            let db = Database::open(&path).unwrap();
            let server = db.save_server(draft("Tiered trend", 30)).unwrap();
            let latest = 2_000_000;
            let raw_start = latest - 2 * 3_600;
            for (offset, value) in [(10, 10.0), (70, 90.0), (130, 20.0)] {
                let mut sample = snapshot(&server.id, raw_start + offset);
                sample.system.cpu_utilization = value;
                db.save_snapshot(&sample).unwrap();
            }
            let long_bucket = bucket_start(latest - 30 * 3_600, LONG_HISTORY_BUCKET_SECONDS);
            for (offset, value) in [(10, 5.0), (310, 75.0)] {
                let mut sample = snapshot(&server.id, long_bucket + offset);
                sample.system.cpu_utilization = value;
                db.save_snapshot(&sample).unwrap();
            }
            db.save_snapshot(&snapshot(&server.id, latest)).unwrap();
            server.id
        };

        let reopened = Database::open(&path).unwrap();
        let history = reopened.get_history(&server_id, 0).unwrap();
        assert_eq!(history.len(), 5);
        let raw_values: Vec<_> = history
            .iter()
            .filter(|point| point.timestamp >= 2_000_000 - 3 * 3_600)
            .map(|point| point.cpu_utilization)
            .collect();
        assert!(raw_values.contains(&10.0));
        assert!(raw_values.contains(&90.0));
        assert!(raw_values.contains(&20.0));
        let recent = reopened
            .get_recent_history(&server_id, 2_000_000 - 3 * 3_600)
            .unwrap();
        assert_eq!(recent.len(), 4);
        assert!(recent.iter().all(|point| !point.is_compacted));
        assert!(recent.iter().any(|point| point.cpu_utilization == 90.0));
        let long = history.iter().find(|point| point.cpu_max == 75.0).unwrap();
        assert!((long.cpu_utilization - 40.0).abs() < 0.01);
        assert_eq!(long.cpu_min, 5.0);

        let uniform = reopened
            .get_compacted_history(
                &server_id,
                2_000_000 - 36 * 3_600,
                LONG_HISTORY_BUCKET_SECONDS,
            )
            .unwrap();
        assert!(uniform.iter().all(|point| point.is_compacted));
        assert!(uniform.iter().any(|point| point.cpu_max == 90.0));
        assert!(uniform.iter().any(|point| point.cpu_max == 75.0));
    }

    #[test]
    fn backfills_hourly_buckets_when_opening_an_existing_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let server_id = {
            let db = Database::open(&path).unwrap();
            let server = db.save_server(draft("Backfill", 30)).unwrap();
            let mut sample = snapshot(&server.id, 21_900);
            sample.system.cpu_utilization = 55.0;
            db.save_snapshot(&sample).unwrap();
            db.connection
                .lock()
                .unwrap()
                .execute("DELETE FROM history_hourly_buckets", [])
                .unwrap();
            server.id
        };

        let reopened = Database::open(&path).unwrap();
        let buckets = reopened.get_history_heatmap(&server_id, 0, 0, &[]).unwrap();
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].sample_count, 1);
        assert_eq!(buckets[0].cpu_utilization, 55.0);
    }

    #[test]
    fn imports_remote_history_incrementally_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db
            .save_server(ServerDraft {
                remote_history_enabled: true,
                ..draft("Remote", 30)
            })
            .unwrap();
        let point = HistoryPoint {
            telemetry_ranges: GpuTelemetryRanges::default(),
            timestamp: 1_722_700_800,
            is_compacted: false,
            cpu_utilization: 12.5,
            memory_utilization: 40.0,
            swap_utilization: 3.0,
            gpu_utilizations: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_memory_utilizations: HashMap::from([("GPU-a".into(), 50.0)]),
            gpu_temperatures_celsius: HashMap::from([("GPU-a".into(), 58.0)]),
            gpu_power_watts: HashMap::from([("GPU-a".into(), 155.5)]),
            gpu_fan_speeds_percent: HashMap::from([("GPU-a".into(), Some(42.0))]),
            gpu_other_user_occupancies: HashMap::from([("GPU-a".into(), false)]),
            cpu_min: 12.5,
            cpu_max: 12.5,
            memory_min: 40.0,
            memory_max: 40.0,
            swap_min: 3.0,
            swap_max: 3.0,
            gpu_mins: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_maxes: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_memory_mins: HashMap::from([("GPU-a".into(), 50.0)]),
            gpu_memory_maxes: HashMap::from([("GPU-a".into(), 50.0)]),
        };

        assert_eq!(
            db.import_remote_history(&server.id, std::slice::from_ref(&point))
                .unwrap(),
            1
        );
        assert_eq!(
            db.import_remote_history(&server.id, std::slice::from_ref(&point))
                .unwrap(),
            0
        );
        let history = db.get_history(&server.id, 0).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].gpu_temperatures_celsius.get("GPU-a"), Some(&58.0));
        assert_eq!(history[0].gpu_power_watts.get("GPU-a"), Some(&155.5));
        assert_eq!(history[0].gpu_fan_speeds_percent.get("GPU-a"), Some(&Some(42.0)));
        let heatmap = db
            .get_history_heatmap(&server.id, 0, 0, &["GPU-a".into()])
            .unwrap();
        assert_eq!(heatmap.len(), 1);
        assert_eq!(heatmap[0].gpu_utilizations.get("GPU-a"), Some(&80.0));
        assert_eq!(
            db.get_server(&server.id)
                .unwrap()
                .remote_history_last_sync_at,
            Some(point.timestamp)
        );
        assert_eq!(
            db.remote_history_cursor(&server.id, point.timestamp + 120)
                .unwrap(),
            point.timestamp - 60
        );

        let usage = UsagePoint { timestamp: point.timestamp + 60, bucket_seconds: 60, gpu_uuid: "GPU-a".into(), username: "alice".into(), active_seconds: 60, memory_mb_seconds: 60_000.0, coverage_seconds: 60 };
        let newer = HistoryPoint { timestamp: point.timestamp + 120, ..point.clone() };
        db.connection.lock().unwrap().execute_batch(
            "CREATE TRIGGER fail_usage BEFORE INSERT ON usage_buckets BEGIN SELECT RAISE(ABORT,'injected usage failure'); END;"
        ).unwrap();
        assert!(db.import_remote_data(&server.id, std::slice::from_ref(&newer), std::slice::from_ref(&usage), newer.timestamp + 3600).is_err());
        assert_eq!(db.get_server(&server.id).unwrap().remote_history_last_sync_at, Some(point.timestamp));
        db.connection.lock().unwrap().execute_batch("DROP TRIGGER fail_usage").unwrap();
        assert_eq!(db.import_remote_data(&server.id, std::slice::from_ref(&newer), std::slice::from_ref(&usage), newer.timestamp + 3600).unwrap(), 2);
        assert_eq!(db.import_remote_data(&server.id, &[newer.clone()], &[usage], newer.timestamp + 3600).unwrap(), 0);
        assert_eq!(db.get_server(&server.id).unwrap().remote_history_last_sync_at, Some(newer.timestamp));
    }

    #[test]
    fn quarantines_foreign_gpu_rows_and_rebuilds_server_history_without_losing_archive() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(ServerDraft {
            remote_history_enabled: true,
            ..draft("Shared home", 30)
        }).unwrap();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64 - 7_200;

        let mut mixed = snapshot(&server.id, timestamp);
        mixed.system.cpu_utilization = 44.0;
        mixed.system.memory_total_bytes = 1_000;
        mixed.system.memory_used_bytes = 500;
        mixed.gpus = vec![
            GpuMetric { uuid: "GPU-own".into(), utilization: 35.0, ..Default::default() },
            GpuMetric { uuid: "GPU-foreign".into(), utilization: 90.0, ..Default::default() },
        ];
        db.save_snapshot(&mixed).unwrap();

        let compacted_timestamp = timestamp - 3_600;
        let mut compacted_snapshot = snapshot(&server.id, compacted_timestamp);
        compacted_snapshot.system.cpu_utilization = 25.0;
        compacted_snapshot.gpus = vec![GpuMetric {
            uuid: "GPU-own".into(),
            utilization: 30.0,
            ..Default::default()
        }];
        db.save_snapshot(&compacted_snapshot).unwrap();
        db.connection.lock().unwrap().execute(
            "UPDATE snapshots SET payload_json=?3 WHERE server_id=?1 AND timestamp=?2",
            params![server.id, compacted_timestamp, serde_json::json!({"historyRangeVersion": 1, "sampleCount": 60, "cpuMin": 20.0, "cpuMax": 30.0}).to_string()],
        ).unwrap();

        let mut local = snapshot(&server.id, timestamp + 60);
        local.system.cpu_utilization = 10.0;
        local.gpus = vec![GpuMetric { uuid: "GPU-own".into(), utilization: 20.0, ..Default::default() }];
        db.save_snapshot(&local).unwrap();
        let mut other_draft = draft("Other endpoint", 30);
        other_draft.host = "10.0.0.2".into();
        let other_server = db.save_server(other_draft).unwrap();
        let mut other_snapshot = snapshot(&other_server.id, timestamp + 120);
        other_snapshot.gpus = vec![GpuMetric {
            uuid: "GPU-foreign".into(),
            utilization: 80.0,
            ..Default::default()
        }];
        db.save_snapshot(&other_snapshot).unwrap();
        let latest_gpu_uuids = db.list_latest_gpu_uuids().unwrap();
        assert_eq!(latest_gpu_uuids[&server.id], HashSet::from(["GPU-own".to_string()]));
        let detected_foreign: HashSet<_> = latest_gpu_uuids
            .iter()
            .filter(|(server_id, _)| *server_id != &server.id)
            .flat_map(|(_, uuids)| uuids.iter().cloned())
            .filter(|uuid| !latest_gpu_uuids[&server.id].contains(uuid))
            .collect();
        assert_eq!(detected_foreign, HashSet::from(["GPU-foreign".to_string()]));

        {
            let connection = db.connection.lock().unwrap();
            connection.execute(
                "INSERT INTO usage_buckets(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,?2,'GPU-own','alice',60,60000,60)",
                params![server.id, hour_start(timestamp)],
            ).unwrap();
            connection.execute(
                "INSERT INTO usage_buckets(server_id,timestamp,gpu_uuid,username,active_seconds,memory_mb_seconds,coverage_seconds) VALUES(?1,?2,'GPU-foreign','bob',60,90000,60)",
                params![server.id, hour_start(timestamp)],
            ).unwrap();
        }

        let foreign = HashSet::from(["GPU-foreign".to_string()]);
        assert_eq!(db.quarantine_foreign_remote_history(&server.id, &foreign).unwrap(), 2);
        assert_eq!(db.quarantine_foreign_remote_history(&server.id, &foreign).unwrap(), 0);

        let history = db.get_history(&server.id, 0).unwrap();
        assert_eq!(history.len(), 2);
        let remaining = history.iter().find(|point| point.timestamp == timestamp + 60).unwrap();
        assert_eq!(remaining.cpu_utilization, 10.0);
        assert_eq!(remaining.gpu_utilizations.get("GPU-own"), Some(&20.0));
        assert!(history.iter().any(|point| point.timestamp == compacted_timestamp));
        let distribution = db.get_usage_distribution(&server.id, 0, 90).unwrap();
        assert_eq!(distribution.users.len(), 1);
        assert_eq!(distribution.users[0].username, "alice");

        let connection = db.connection.lock().unwrap();
        let archived: i64 = connection.query_row(
            "SELECT COUNT(*) FROM remote_history_quarantine WHERE server_id=?1",
            [&server.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(archived, 2);
        let scan_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM remote_history_quarantine_scans WHERE server_id=?1",
            [&server.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(scan_count, 1);
        let archived_snapshot: String = connection.query_row(
            "SELECT payload_json FROM remote_history_quarantine WHERE server_id=?1 AND entity_type='snapshot'",
            [&server.id],
            |row| row.get(0),
        ).unwrap();
        assert!(archived_snapshot.contains("GPU-foreign"));
        let cursor: Option<i64> = connection.query_row(
            "SELECT remote_history_last_sync_at FROM servers WHERE id=?1",
            [&server.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(cursor, Some(timestamp + 60));
        let (sample_count, cpu_sum, gpu_json): (i64, f64, String) = connection.query_row(
            "SELECT sample_count,cpu_sum,gpu_utilization_sums_json FROM history_hourly_buckets WHERE server_id=?1 AND timestamp=?2",
            params![server.id, hour_start(timestamp + 60)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(sample_count, 1);
        assert_eq!(cpu_sum, 10.0);
        assert_eq!(serde_json::from_str::<HashMap<String, f64>>(&gpu_json).unwrap().get("GPU-own"), Some(&20.0));
        let compacted_bucket_count: i64 = connection.query_row(
            "SELECT sample_count FROM history_hourly_buckets WHERE server_id=?1 AND timestamp=?2",
            params![server.id, hour_start(compacted_timestamp)],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(compacted_bucket_count, 60);
    }

    #[test]
    fn keeps_remote_gpu_telemetry_when_old_samples_are_compacted() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(ServerDraft {
            remote_history_enabled: true,
            ..draft("Remote telemetry", 30)
        }).unwrap();
        let old = HistoryPoint {
            telemetry_ranges: GpuTelemetryRanges::default(),
            timestamp: 1_722_700_800,
            is_compacted: false,
            cpu_utilization: 12.5,
            memory_utilization: 40.0,
            swap_utilization: 3.0,
            gpu_utilizations: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_memory_utilizations: HashMap::from([("GPU-a".into(), 50.0)]),
            gpu_temperatures_celsius: HashMap::from([("GPU-a".into(), 58.0)]),
            gpu_power_watts: HashMap::from([("GPU-a".into(), 155.5)]),
            gpu_fan_speeds_percent: HashMap::from([("GPU-a".into(), Some(42.0))]),
            gpu_other_user_occupancies: HashMap::from([("GPU-a".into(), false)]),
            cpu_min: 12.5,
            cpu_max: 12.5,
            memory_min: 40.0,
            memory_max: 40.0,
            swap_min: 3.0,
            swap_max: 3.0,
            gpu_mins: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_maxes: HashMap::from([("GPU-a".into(), 80.0)]),
            gpu_memory_mins: HashMap::from([("GPU-a".into(), 50.0)]),
            gpu_memory_maxes: HashMap::from([("GPU-a".into(), 50.0)]),
        };
        let latest = HistoryPoint { timestamp: old.timestamp + 4 * 3600, ..old.clone() };

        assert_eq!(db.import_remote_history(&server.id, &[old, latest]).unwrap(), 2);
        let history = db.get_history(&server.id, 0).unwrap();
        let compacted = history.iter().find(|point| point.is_compacted).unwrap();
        assert_eq!(compacted.gpu_temperatures_celsius.get("GPU-a"), Some(&58.0));
        assert_eq!(compacted.gpu_power_watts.get("GPU-a"), Some(&155.5));
        assert_eq!(compacted.gpu_fan_speeds_percent.get("GPU-a"), Some(&Some(42.0)));
    }

    #[test]
    fn migrates_minute_usage_to_verified_hourly_buckets_once() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE servers(id TEXT PRIMARY KEY);
             INSERT INTO servers VALUES('server-a');
             CREATE TABLE storage_migrations(key TEXT PRIMARY KEY,applied_at INTEGER NOT NULL);
             CREATE TABLE local_usage_minutes(server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,PRIMARY KEY(server_id,timestamp));
             CREATE TABLE usage_buckets(server_id TEXT NOT NULL,timestamp INTEGER NOT NULL,gpu_uuid TEXT NOT NULL,username TEXT NOT NULL,active_seconds INTEGER NOT NULL,memory_mb_seconds REAL NOT NULL,coverage_seconds INTEGER NOT NULL,PRIMARY KEY(server_id,timestamp,gpu_uuid,username));
             CREATE INDEX idx_usage_lookup ON usage_buckets(server_id,timestamp);
             INSERT INTO local_usage_minutes VALUES('server-a',7260);
             INSERT INTO usage_buckets VALUES
               ('server-a',7260,'GPU-a','__racktop_coverage__',0,0,60),
               ('server-a',7260,'GPU-a','alice',60,120000,60),
               ('server-a',7320,'GPU-a','__racktop_coverage__',0,0,60),
               ('server-a',7320,'GPU-a','alice',60,180000,60);"
        ).unwrap();

        migrate_usage_to_hourly(&mut connection).unwrap();
        migrate_usage_to_hourly(&mut connection).unwrap();
        let row: (i64, f64, i64) = connection.query_row(
            "SELECT active_seconds,memory_mb_seconds,coverage_seconds FROM usage_buckets WHERE timestamp=7200 AND username='alice'",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        ).unwrap();
        assert_eq!(row, (120, 300_000.0, 120));
        let coverage: i64 = connection.query_row("SELECT coverage_seconds FROM usage_buckets WHERE timestamp=7200 AND username='__racktop_coverage__'", [], |row| row.get(0)).unwrap();
        assert_eq!(coverage, 120);
        let remote_minutes: i64 = connection
            .query_row("SELECT COUNT(*) FROM remote_usage_minutes", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(remote_minutes, 1);
        let old_table: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='usage_buckets_minute_backup')", [], |row| row.get(0)).unwrap();
        assert!(!old_table);
    }

    #[test]
    fn automatic_usage_migration_keeps_a_verified_backup_until_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sqlite");
        let server_id;
        {
            let db = Database::open(&path).unwrap();
            server_id = db.save_server(draft("Backup migration", 90)).unwrap().id;
            let connection = db.connection.lock().unwrap();
            connection.execute("DELETE FROM storage_migrations WHERE key='usage-hourly-v1'", []).unwrap();
            connection.execute("INSERT INTO usage_buckets VALUES(?1,7260,'GPU-a',?2,60,120000,60)", params![server_id, USAGE_COVERAGE_USER]).unwrap();
            connection.execute("INSERT INTO usage_buckets VALUES(?1,7320,'GPU-a',?2,60,180000,60)", params![server_id, USAGE_COVERAGE_USER]).unwrap();
        }
        let backup_path = usage_migration_backup_path(&path);
        {
            let db = Database::open(&path).unwrap();
            Database::migrate_usage_in_background(&path).unwrap();
            assert!(backup_path.exists());
            assert!(database_integrity_ok(&db.connection.lock().unwrap()));
            let row: (i64, i64) = db.connection.lock().unwrap().query_row("SELECT timestamp,coverage_seconds FROM usage_buckets", [], |row| Ok((row.get(0)?,row.get(1)?))).unwrap();
            assert_eq!(row, (7_200, 120));
        }
        let reopened = Database::open(&path).unwrap();
        Database::migrate_usage_in_background(&path).unwrap();
        assert!(!backup_path.exists());
        assert!(!sqlite_sidecar_path(&backup_path, "-wal").exists());
        assert!(!sqlite_sidecar_path(&backup_path, "-shm").exists());
        assert!(database_integrity_ok(&reopened.connection.lock().unwrap()));
    }

    #[test]
    fn remote_hourly_usage_is_idempotent_and_waits_for_completed_hours() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Remote hourly usage", 90)).unwrap();
        let minute = 8 * 3_600;
        let points = vec![
            UsagePoint {
                timestamp: minute,
                bucket_seconds: 3_600,
                gpu_uuid: "GPU-a".into(),
                username: USAGE_COVERAGE_USER.into(),
                active_seconds: 0,
                memory_mb_seconds: 0.0,
                coverage_seconds: 60,
            },
            UsagePoint {
                timestamp: minute,
                bucket_seconds: 3_600,
                gpu_uuid: "GPU-a".into(),
                username: "alice".into(),
                active_seconds: 60,
                memory_mb_seconds: 120_000.0,
                coverage_seconds: 60,
            },
            UsagePoint {
                timestamp: minute,
                bucket_seconds: 3_600,
                gpu_uuid: "GPU-a".into(),
                username: "bob".into(),
                active_seconds: 60,
                memory_mb_seconds: 60_000.0,
                coverage_seconds: 60,
            },
        ];
        assert_eq!(
            db.import_remote_usage(&server.id, &points, 10 * 3_600)
                .unwrap(),
            3
        );
        assert_eq!(
            db.import_remote_usage(&server.id, &points, 10 * 3_600)
                .unwrap(),
            0
        );
        let distribution = db.get_usage_distribution(&server.id, 0, 90).unwrap();
        assert_eq!(distribution.coverage_gpu_seconds, 60);
        assert_eq!(
            distribution
                .users
                .iter()
                .map(|user| user.active_seconds)
                .sum::<i64>(),
            120
        );
        let current = UsagePoint {
            timestamp: 10 * 3_600 + 60,
            ..points[0].clone()
        };
        assert_eq!(
            db.import_remote_usage(&server.id, &[current], 10 * 3_600 + 120)
                .unwrap(),
            0
        );
    }

    #[test]
    fn local_usage_is_recorded_once_per_minute_and_wins_over_remote_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Usage", 30)).unwrap();
        let mut sample = snapshot(&server.id, 1_000_019);
        sample.gpus = vec![
            GpuMetric {
                index: 0,
                name: "GPU 0".into(),
                uuid: "GPU-a".into(),
                utilization: 50.0,
                memory_utilization: 0.0,
                memory_used_mb: 0.0,
                memory_total_mb: 40_000.0,
                temperature_celsius: 40.0,
                power_watts: 80.0,
                power_limit_watts: None,
                ..Default::default()
            },
            GpuMetric {
                index: 1,
                name: "GPU 1".into(),
                uuid: "GPU-b".into(),
                utilization: 0.0,
                memory_utilization: 0.0,
                memory_used_mb: 0.0,
                memory_total_mb: 40_000.0,
                temperature_celsius: 40.0,
                power_watts: 80.0,
                power_limit_watts: None,
                ..Default::default()
            },
        ];
        sample.processes = vec![
            gpu_process("GPU-a", "alice", "python train.py", 2_000.0),
            gpu_process("GPU-a", "alice", "python worker.py", 1_000.0),
            gpu_process("GPU-a", "root", "python service.py", 10_000.0),
            gpu_process("GPU-a", "bob", "/opt/codex service", 10_000.0),
        ];

        assert_eq!(db.save_local_usage(&sample).unwrap(), 3);
        assert_eq!(db.save_local_usage(&sample).unwrap(), 0);
        let distribution = db.get_usage_distribution(&server.id, 0, 30).unwrap();
        assert_eq!(distribution.coverage_gpu_seconds, 120);
        assert_eq!(distribution.users.len(), 1);
        assert_eq!(distribution.users[0].username, "alice");
        assert_eq!(distribution.users[0].active_seconds, 60);
        assert_eq!(distribution.users[0].memory_mb_seconds, 180_000.0);

        let remote = UsagePoint {
            timestamp: 999_960,
            bucket_seconds: 60,
            gpu_uuid: "GPU-a".into(),
            username: "remote-user".into(),
            active_seconds: 60,
            memory_mb_seconds: 60_000.0,
            coverage_seconds: 60,
        };
        assert_eq!(
            db.import_remote_usage(&server.id, &[remote], 1_004_400)
                .unwrap(),
            0
        );
        assert_eq!(
            db.get_usage_distribution(&server.id, 0, 30)
                .unwrap()
                .users
                .len(),
            1
        );
    }

    #[test]
    fn local_usage_cleanup_keeps_only_ninety_days() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let server = db.save_server(draft("Usage retention", 30)).unwrap();
        let mut old = snapshot(&server.id, 1_000_000);
        old.gpus.push(GpuMetric {
            index: 0,
            name: "GPU".into(),
            uuid: "GPU-a".into(),
            utilization: 0.0,
            memory_utilization: 0.0,
            memory_used_mb: 0.0,
            memory_total_mb: 40_000.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        });
        db.save_local_usage(&old).unwrap();
        let mut current = old.clone();
        current.timestamp += 91 * 86_400;
        db.save_local_usage(&current).unwrap();
        let distribution = db.get_usage_distribution(&server.id, 0, 90).unwrap();
        assert_eq!(distribution.coverage_gpu_seconds, 60);
    }

    #[test]
    fn idle_reservations_round_trip_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let saved = db
            .save_idle_reservation(IdleReservation {
                id: "reservation-1".into(),
                name: "  A100 预约  ".into(),
                filters: serde_json::json!({ "gpuMemoryGb": 40, "duration": 0 }),
                created_at: 1_000,
                expires_at: Some(2_000),
                notify_mode: "continuous".into(),
                status: "active".into(),
                matched_gpu_keys: vec!["server-1:gpu-0".into()],
                current_available_gpu_keys: vec![],
                pending_confirmation_gpu_keys: vec![],
            })
            .unwrap();
        assert_eq!(saved.name, "A100 预约");

        let reservations = db.list_idle_reservations().unwrap();
        assert_eq!(reservations.len(), 1);
        assert_eq!(reservations[0].filters["gpuMemoryGb"], 40);
        assert_eq!(reservations[0].matched_gpu_keys, vec!["server-1:gpu-0"]);

        db.delete_idle_reservation("reservation-1").unwrap();
        assert!(db.list_idle_reservations().unwrap().is_empty());
    }

    #[test]
    fn rejects_duplicate_connection_targets_and_deletes_history() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("test.sqlite")).unwrap();
        let saved = db.save_server(draft("first", 30)).unwrap();
        let duplicate = db.save_server(ServerDraft {
            name: "duplicate".into(),
            ..draft("duplicate", 30)
        });
        assert!(duplicate.unwrap_err().contains("服务器已存在"));

        db.save_snapshot(&snapshot(&saved.id, 1_000_000)).unwrap();
        db.delete_server(&saved.id).unwrap();
        assert!(db.list_servers().unwrap().is_empty());
        assert!(db.get_history(&saved.id, 0).unwrap().is_empty());
    }

    #[test]
    fn remote_cleanup_queue_survives_local_delete_in_isolated_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("cleanup.sqlite")).unwrap();
        let saved = db
            .save_server(ServerDraft {
                remote_history_enabled: true,
                ..draft("cleanup", 30)
            })
            .unwrap();
        db.enqueue_remote_cleanup(&saved, 10_000, "offline", Some("ssh-ed25519 test-key"))
            .unwrap();
        db.delete_server_record(&saved.id, false).unwrap();

        let tasks = db.list_remote_cleanup_tasks().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].server.name, "cleanup");
        assert_eq!(tasks[0].expires_at, 10_000 + 86_400);
        assert_eq!(
            tasks[0].managed_public_key.as_deref(),
            Some("ssh-ed25519 test-key")
        );

        db.finish_remote_cleanup(&saved.id, false).unwrap();
        assert!(db.list_remote_cleanup_tasks().unwrap().is_empty());
    }

    #[test]
    fn disk_scan_recovers_interrupted_round_without_losing_successful_pair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("disk-scan.sqlite");
        let server_id;
        {
            let db = Database::open(&path).unwrap();
            server_id = db.save_server(draft("disk-scan", 30)).unwrap().id;
            let mut state = DiskScanState::new(&server_id);
            state.prepare(&["/data".into(), "/slow".into()], 100, false);
            state.mounts[0].status = MountScanStatus::Success;
            state.mounts[0].collected_at = Some(110);
            state.mounts[0].result = Some(crate::models::DiskMetric { mount_point: "/data".into(), total_bytes: 100, used_bytes: 40, available_bytes: 50, current_user_used_bytes: Some(10) });
            db.save_disk_scan(&state).unwrap();
        }
        let db = Database::open(&path).unwrap();
        let state = db.get_disk_scan(&server_id).unwrap().unwrap();
        assert!(!state.queued && !state.running);
        assert_eq!(state.mounts[0].result.as_ref().unwrap().current_user_used_bytes, Some(10));
        assert_eq!(state.mounts[0].collected_at, Some(110));
        assert_eq!(state.mounts[1].status, MountScanStatus::ConnectionFailed);
        assert!(state.retry_at.unwrap() >= crate::disk_scan::now() + crate::disk_scan::RETRY_SECONDS - 1);
        db.delete_server_record(&server_id, false).unwrap();
        assert!(db.get_disk_scan(&server_id).unwrap().is_none());
    }

    #[test]
    fn migrates_and_stores_capacity_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite");
        let legacy = Connection::open(&path).unwrap();
        legacy.execute_batch("CREATE TABLE snapshots (id INTEGER PRIMARY KEY AUTOINCREMENT, server_id TEXT NOT NULL, timestamp INTEGER NOT NULL, cpu_utilization REAL NOT NULL, memory_utilization REAL NOT NULL, gpu_json TEXT NOT NULL, payload_json TEXT NOT NULL);").unwrap();
        drop(legacy);

        let db = Database::open(&path).unwrap();
        let server = db.save_server(draft("GPU memory", 30)).unwrap();
        let mut sample = snapshot(&server.id, 1_000_000);
        sample.system.swap_used_bytes = 512;
        sample.system.swap_total_bytes = 2048;
        sample.gpus.push(GpuMetric {
            index: 0,
            name: "NVIDIA Test".into(),
            uuid: "GPU-memory".into(),
            utilization: 40.0,
            memory_utilization: 20.0,
            memory_used_mb: 10_240.0,
            memory_total_mb: 40_960.0,
            temperature_celsius: 40.0,
            power_watts: 80.0,
            power_limit_watts: None,
            ..Default::default()
        });
        db.save_snapshot(&sample).unwrap();

        let history = db.get_history(&server.id, 0).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].swap_utilization, 25.0);
        assert_eq!(
            history[0].gpu_memory_utilizations.get("GPU-memory"),
            Some(&25.0)
        );
    }

    #[test]
    fn migrates_server_location_without_losing_existing_servers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-servers.sqlite");
        let legacy = Connection::open(&path).unwrap();
        legacy.execute_batch(
            "CREATE TABLE servers (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
                username TEXT NOT NULL, ssh_alias TEXT, identity_file TEXT, proxy_jump TEXT,
                tags_json TEXT NOT NULL DEFAULT '[]', sampling_interval_seconds INTEGER NOT NULL DEFAULT 2,
                history_retention_days INTEGER NOT NULL DEFAULT 30, auth_method TEXT NOT NULL DEFAULT 'sshAgent',
                status TEXT NOT NULL DEFAULT 'unknown', last_error TEXT, last_seen_at INTEGER
            );
            INSERT INTO servers (id,name,host,port,username) VALUES ('legacy','Legacy GPU','10.0.0.9',22,'test');",
        ).unwrap();
        drop(legacy);

        let db = Database::open(&path).unwrap();
        let existing = db.get_server("legacy").unwrap();
        assert_eq!(existing.name, "Legacy GPU");
        assert_eq!(existing.location, None);
        assert_eq!(existing.sort_order, 0);

        let updated = db
            .save_server(ServerDraft {
                id: Some(existing.id),
                location: Some("Lab 301 / Rack R2 / U18".into()),
                ..draft("Legacy GPU", 30)
            })
            .unwrap();
        assert_eq!(updated.location.as_deref(), Some("Lab 301 / Rack R2 / U18"));
    }

    #[test]
    fn rejects_server_names_longer_than_sidebar_limit() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("server-name-limit.sqlite")).unwrap();
        let result = db.save_server(ServerDraft {
            name: "server-name-that-is-longer-than-24".into(),
            ..draft("short", 30)
        });
        assert_eq!(result.unwrap_err(), "服务器名称不能超过 24 个字符");
    }

    #[test]
    fn project_round_trip_preserves_target_paths_and_priority() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("projects.sqlite")).unwrap();
        let source = db.save_server(draft("Source", 30)).unwrap();
        let target = db
            .save_server(ServerDraft {
                host: "10.0.0.2".into(),
                ..draft("Target", 30)
            })
            .unwrap();
        let dataset = db
            .save_project(ProjectDraft {
                id: None,
                name: "Shared data".into(),
                kind: "dataset".into(),
                source_server_id: source.id.clone(),
                source_path: "~/datasets/shared".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id.clone(),
                    path: "~/datasets/shared-copy".into(),
                }],
            })
            .unwrap();
        let model = db
            .save_project(ProjectDraft {
                id: None,
                name: "Shared model".into(),
                kind: "model".into(),
                source_server_id: source.id.clone(),
                source_path: "~/models/shared".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id.clone(),
                    path: "~/models/shared-copy".into(),
                }],
            })
            .unwrap();
        let project = db
            .save_project(ProjectDraft {
                id: None,
                name: "Training".into(),
                kind: "project".into(),
                source_server_id: source.id,
                source_path: "~/training".into(),
                dataset_ids: vec![dataset.id.clone()],
                model_ids: vec![model.id.clone()],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id,
                    path: "~/training".into(),
                }],
            })
            .unwrap();

        let projects = db.list_projects().unwrap();
        assert_eq!(projects.len(), 3);
        assert_eq!(projects[0].id, project.id);
        assert_eq!(projects[0].dataset_ids, vec![dataset.id.clone()]);
        assert_eq!(projects[0].model_ids, vec![model.id.clone()]);
        assert!(
            projects
                .iter()
                .any(|item| item.id == dataset.id
                    && item.targets[0].path == "~/datasets/shared-copy")
        );
        assert!(
            projects
                .iter()
                .any(|item| item.id == model.id && item.targets[0].path == "~/models/shared-copy")
        );

        db.delete_project(&dataset.id).unwrap();
        db.delete_project(&model.id).unwrap();
        let remaining = db.list_projects().unwrap();
        assert_eq!(remaining.len(), 1);
        assert!(remaining[0].dataset_ids.is_empty());
        assert!(remaining[0].model_ids.is_empty());
    }

    #[test]
    fn project_save_preserves_synced_target_when_only_trailing_slashes_change() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("project-path-normalization.sqlite")).unwrap();
        let source = db.save_server(draft("Source", 30)).unwrap();
        let target = db
            .save_server(ServerDraft {
                host: "10.0.0.2".into(),
                ..draft("Target", 30)
            })
            .unwrap();
        let project = db
            .save_project(ProjectDraft {
                id: None,
                name: "Training".into(),
                kind: "project".into(),
                source_server_id: source.id.clone(),
                source_path: "~/training".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id.clone(),
                    path: "~/training-copy".into(),
                }],
            })
            .unwrap();
        let mut synced_target = project.targets[0].clone();
        synced_target.status = "synced".into();
        synced_target.last_synced_at = Some(100);
        db.update_project_checks(
            &project.id,
            true,
            true,
            10,
            1,
            Some(100),
            &[synced_target],
            "synced",
            None,
        )
        .unwrap();

        let saved = db
            .save_project(ProjectDraft {
                id: Some(project.id),
                name: "Training".into(),
                kind: "project".into(),
                source_server_id: source.id,
                source_path: "~/training/".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id,
                    path: "~/training-copy/".into(),
                }],
            })
            .unwrap();

        assert_eq!(saved.targets[0].status, "synced");
        assert_eq!(saved.targets[0].last_synced_at, Some(100));
    }

    #[test]
    fn changing_project_source_invalidates_previous_sync_state() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("project-source-change.sqlite")).unwrap();
        let source = db.save_server(draft("Source", 30)).unwrap();
        let replacement = db
            .save_server(ServerDraft {
                host: "10.0.0.2".into(),
                ..draft("Replacement", 30)
            })
            .unwrap();
        let target = db
            .save_server(ServerDraft {
                host: "10.0.0.3".into(),
                ..draft("Target", 30)
            })
            .unwrap();
        let project = db
            .save_project(ProjectDraft {
                id: None,
                name: "Training".into(),
                kind: "project".into(),
                source_server_id: source.id,
                source_path: "~/training".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id.clone(),
                    path: "~/training".into(),
                }],
            })
            .unwrap();
        db.mark_project_synced(
            &project.id,
            &target.id,
            8_192,
            12,
            Some(1_700_000_000),
            8_192,
            12,
            Some(1_700_000_000),
            true,
        )
        .unwrap();

        let updated = db
            .save_project(ProjectDraft {
                id: Some(project.id),
                name: "Training".into(),
                kind: "project".into(),
                source_server_id: replacement.id,
                source_path: "~/training-v2".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: target.id,
                    path: "~/training".into(),
                }],
            })
            .unwrap();

        assert_eq!(updated.status, "unknown");
        assert_eq!(updated.targets[0].status, "unknown");
        assert_eq!(updated.targets[0].synced_source_size_bytes, None);
        assert_eq!(updated.targets[0].synced_source_file_count, None);
    }

    #[test]
    fn project_paths_reject_roots_parent_segments_and_overlap() {
        assert!(dangerous_sync_path("/"));
        assert!(dangerous_sync_path("~/"));
        assert!(dangerous_sync_path("$HOME"));
        assert!(dangerous_sync_path("~/projects/../secrets"));
        assert!(!dangerous_sync_path("~/projects/demo"));
        assert!(project_paths_overlap(
            "~/projects/demo",
            "~/projects/demo/checkpoints"
        ));
        assert!(project_paths_overlap(
            "~/projects/demo/checkpoints",
            "~/projects/demo"
        ));
        assert!(!project_paths_overlap(
            "~/projects/demo",
            "~/projects/demo-2"
        ));
    }

    #[test]
    fn interrupted_project_sync_recovers_as_paused_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project-paused.sqlite");
        let (project_id, target_id) = {
            let db = Database::open(&path).unwrap();
            let source = db.save_server(draft("Source", 30)).unwrap();
            let target = db
                .save_server(ServerDraft {
                    host: "10.0.0.2".into(),
                    ..draft("Target", 30)
                })
                .unwrap();
            let project = db
                .save_project(ProjectDraft {
                    id: None,
                    name: "Training".into(),
                    kind: "project".into(),
                    source_server_id: source.id,
                    source_path: "~/training".into(),
                    dataset_ids: vec![],
                    model_ids: vec![],
                    targets: vec![crate::models::ProjectTargetDraft {
                        server_id: target.id.clone(),
                        path: "~/training".into(),
                    }],
                })
                .unwrap();
            db.mark_project_syncing(&project.id, &target.id).unwrap();
            (project.id, target.id)
        };

        let reopened = Database::open(&path).unwrap();
        let project = reopened.get_project(&project_id).unwrap();
        let target = project
            .targets
            .iter()
            .find(|item| item.server_id == target_id)
            .unwrap();
        assert_eq!(target.status, "paused");
        assert_eq!(target.error.as_deref(), Some("上次同步被中断，可继续同步"));
    }

    #[test]
    fn deleting_server_keeps_source_projects_and_removes_only_target_links() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("project-server-delete.sqlite")).unwrap();
        let removed = db.save_server(draft("Removed", 30)).unwrap();
        let remaining = db
            .save_server(ServerDraft {
                host: "10.0.0.2".into(),
                ..draft("Remaining", 30)
            })
            .unwrap();
        let dataset = db
            .save_project(ProjectDraft {
                id: None,
                name: "Dataset".into(),
                kind: "dataset".into(),
                source_server_id: removed.id.clone(),
                source_path: "~/dataset".into(),
                dataset_ids: vec![],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: remaining.id.clone(),
                    path: "~/dataset".into(),
                }],
            })
            .unwrap();
        let project = db
            .save_project(ProjectDraft {
                id: None,
                name: "Project".into(),
                kind: "project".into(),
                source_server_id: remaining.id,
                source_path: "~/project".into(),
                dataset_ids: vec![dataset.id.clone()],
                model_ids: vec![],
                targets: vec![crate::models::ProjectTargetDraft {
                    server_id: removed.id.clone(),
                    path: "~/project".into(),
                }],
            })
            .unwrap();

        db.delete_server(&removed.id).unwrap();

        let projects = db.list_projects().unwrap();
        let kept_dataset = projects.iter().find(|item| item.id == dataset.id).unwrap();
        let kept_project = projects.iter().find(|item| item.id == project.id).unwrap();
        assert_eq!(kept_dataset.status, "error");
        assert!(!kept_dataset.source_exists);
        assert_eq!(kept_dataset.last_error.as_deref(), Some("主服务器已移除"));
        assert_eq!(kept_project.dataset_ids, vec![dataset.id]);
        assert!(kept_project.targets.is_empty());
        assert!(db.get_server(&removed.id).is_err());
    }

    #[test]
    fn migrates_legacy_project_foreign_key_before_server_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-project-source.sqlite");
        let (source_id, project_id) = {
            let db = Database::open(&path).unwrap();
            let source = db.save_server(draft("Legacy source", 30)).unwrap();
            let project = db
                .save_project(ProjectDraft {
                    id: None,
                    name: "Legacy project".into(),
                    kind: "project".into(),
                    source_server_id: source.id.clone(),
                    source_path: "~/legacy-project".into(),
                    dataset_ids: vec![],
                    model_ids: vec![],
                    targets: vec![],
                })
                .unwrap();
            (source.id, project.id)
        };

        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "PRAGMA foreign_keys=OFF;
             DROP INDEX idx_projects_updated;
             ALTER TABLE projects RENAME TO projects_without_source_fk;
             CREATE TABLE projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                source_server_id TEXT NOT NULL,
                source_path TEXT NOT NULL,
                source_exists INTEGER NOT NULL DEFAULT 0,
                source_is_directory INTEGER NOT NULL DEFAULT 0,
                source_size_bytes INTEGER NOT NULL DEFAULT 0,
                source_file_count INTEGER NOT NULL DEFAULT 0,
                source_modified_at INTEGER,
                dataset_ids_json TEXT NOT NULL DEFAULT '[]',
                model_ids_json TEXT NOT NULL DEFAULT '[]',
                targets_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                last_sync_at INTEGER,
                status TEXT NOT NULL DEFAULT 'unknown',
                last_error TEXT,
                FOREIGN KEY(source_server_id) REFERENCES servers(id) ON DELETE CASCADE
             );
             INSERT INTO projects SELECT * FROM projects_without_source_fk;
             DROP TABLE projects_without_source_fk;
             CREATE INDEX idx_projects_updated ON projects(updated_at DESC);",
            )
            .unwrap();
        drop(legacy);

        let db = Database::open(&path).unwrap();
        db.delete_server(&source_id).unwrap();
        let project = db.get_project(&project_id).unwrap();
        assert_eq!(project.status, "error");
        assert_eq!(project.last_error.as_deref(), Some("主服务器已移除"));
        assert_eq!(project.source_server_id, source_id);
    }

    #[test]
    fn collection_route_revision_detects_edits_and_deletion() {
        let directory = tempfile::tempdir().unwrap();
        let db = Database::open(&directory.path().join("revision.sqlite")).unwrap();
        let server = db.save_server(draft("localhost", 1)).unwrap();
        let revision = db.ssh_route_revision(&server.id).unwrap();
        let mut edited = draft("localhost", 1);
        edited.id = Some(server.id.clone());
        edited.host = "127.0.0.1".into();
        db.save_server(edited).unwrap();
        assert_ne!(db.ssh_route_revision(&server.id).unwrap(), revision);
        db.connection.lock().unwrap().execute("DELETE FROM servers WHERE id=?1", [&server.id]).unwrap();
        assert!(db.ssh_route_revision(&server.id).is_err());
    }

}
