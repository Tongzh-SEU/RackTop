use crate::agent_hub;
use crate::ai_manager;
use crate::collector;
use crate::experiments;
use crate::models::{
    AgentAccountDraft, AgentDialogueRequest, AgentRouteRequest, AiDispatchRequest,
    CompactRelaySnapshot, ExperimentJobDraft, ExperimentRunnerConfig, ExperimentScanSourceDraft,
    ProjectDraft, ProjectGpuAllocationDraft, RelayChannelDraft,
};
use crate::project_sync;
use crate::relay;
use crate::storage::Database;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub mutating: bool,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDefinition {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptDefinition {
    pub name: String,
    pub description: String,
    pub arguments: Vec<Value>,
}

pub fn list_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "racktop_get_cluster_overview".into(),
            description: "Get aggregated overview of all servers, GPUs, projects, GPU allocations, active experiments, and AI providers.".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "cluster".into(),
        },
        ToolDefinition {
            name: "racktop_list_servers".into(),
            description: "List all configured GPU servers and their connection status.".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "cluster".into(),
        },
        ToolDefinition {
            name: "racktop_get_server_snapshot".into(),
            description: "Get the latest telemetry snapshot for a server (or trigger fresh SSH collection if refresh=true).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "serverId": { "type": "string", "description": "Target server ID" },
                    "refresh": { "type": "boolean", "description": "If true, collect live snapshot over SSH" }
                },
                "required": ["serverId"]
            }),
            mutating: false,
            category: "cluster".into(),
        },
        ToolDefinition {
            name: "racktop_list_idle_gpus".into(),
            description: "Find available/idle GPUs across servers, annotated with project GPU allocations so agents avoid conflicts.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "minFreeMemoryGb": { "type": "number", "description": "Minimum free VRAM in GB (default 0)" },
                    "serverId": { "type": "string", "description": "Optional server filter" },
                    "excludeAllocated": { "type": "boolean", "description": "Exclude GPUs exclusively allocated to projects (default false)" }
                }
            }),
            mutating: false,
            category: "cluster".into(),
        },
        ToolDefinition {
            name: "racktop_list_projects".into(),
            description: "List all projects, datasets, and models with sync targets and GPU allocations.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["project", "dataset", "model"] }
                }
            }),
            mutating: false,
            category: "projects".into(),
        },
        ToolDefinition {
            name: "racktop_save_project".into(),
            description: "Create or update a project, dataset, or model sync entry.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["project", "dataset", "model"] },
                    "sourceServerId": { "type": "string" },
                    "sourcePath": { "type": "string" },
                    "datasetIds": { "type": "array", "items": { "type": "string" } },
                    "modelIds": { "type": "array", "items": { "type": "string" } },
                    "targets": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "serverId": { "type": "string" },
                                "path": { "type": "string" }
                            },
                            "required": ["serverId", "path"]
                        }
                    }
                },
                "required": ["name", "kind", "sourceServerId", "sourcePath"]
            }),
            mutating: true,
            category: "projects".into(),
        },
        ToolDefinition {
            name: "racktop_sync_project".into(),
            description: "Trigger synchronization of a project/dataset/model to a target server.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "targetServerId": { "type": "string" },
                    "force": { "type": "boolean" }
                },
                "required": ["projectId", "targetServerId"]
            }),
            mutating: true,
            category: "projects".into(),
        },
        ToolDefinition {
            name: "racktop_list_gpu_allocations".into(),
            description: "List project-to-GPU allocations down to exact (serverId, gpuIndex) granularity, enriched with live GPU telemetry.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "serverId": { "type": "string" },
                    "status": { "type": "string", "enum": ["active", "paused", "released"] }
                }
            }),
            mutating: false,
            category: "allocations".into(),
        },
        ToolDefinition {
            name: "racktop_check_gpu_allocation_conflicts".into(),
            description: "Check whether assigning a specific server's GPU index conflicts with existing project GPU allocations.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "gpuIndex": { "type": "integer", "minimum": 0 },
                    "mode": { "type": "string", "enum": ["exclusive", "shared"] },
                    "projectId": { "type": "string" },
                    "excludeAllocationId": { "type": "string" }
                },
                "required": ["serverId", "gpuIndex"]
            }),
            mutating: false,
            category: "allocations".into(),
        },
        ToolDefinition {
            name: "racktop_create_gpu_allocation".into(),
            description: "Assign a specific GPU index on a specific server to a project (supports exclusive/shared mode, priority, and forceReassign).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "serverId": { "type": "string" },
                    "gpuIndex": { "type": "integer", "minimum": 0 },
                    "mode": { "type": "string", "enum": ["exclusive", "shared"] },
                    "status": { "type": "string", "enum": ["active", "paused", "released"] },
                    "priority": { "type": "integer" },
                    "assignedBy": { "type": "string" },
                    "note": { "type": "string" },
                    "forceReassign": { "type": "boolean" }
                },
                "required": ["projectId", "serverId", "gpuIndex"]
            }),
            mutating: true,
            category: "allocations".into(),
        },
        ToolDefinition {
            name: "racktop_update_gpu_allocation".into(),
            description: "Dynamically update an existing project GPU allocation (server, gpuIndex, project, mode, status, priority, or note).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "projectId": { "type": "string" },
                    "serverId": { "type": "string" },
                    "gpuIndex": { "type": "integer", "minimum": 0 },
                    "mode": { "type": "string", "enum": ["exclusive", "shared"] },
                    "status": { "type": "string", "enum": ["active", "paused", "released"] },
                    "priority": { "type": "integer" },
                    "assignedBy": { "type": "string" },
                    "note": { "type": "string" },
                    "forceReassign": { "type": "boolean" }
                },
                "required": ["id"]
            }),
            mutating: true,
            category: "allocations".into(),
        },
        ToolDefinition {
            name: "racktop_delete_gpu_allocation".into(),
            description: "Release and delete a project GPU allocation by ID.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }),
            mutating: true,
            category: "allocations".into(),
        },
        ToolDefinition {
            name: "racktop_list_experiment_scan_sources".into(),
            description: "List configured automated experiment scan directories / manifests.".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_save_experiment_scan_source".into(),
            description: "Create or update an experiment script scan source (local directory or remote SSH directory).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "projectId": { "type": "string" },
                    "sourceType": { "type": "string", "enum": ["local_dir", "remote_ssh"] },
                    "serverId": { "type": "string" },
                    "path": { "type": "string" },
                    "pattern": { "type": "string" },
                    "executionTarget": { "type": "string", "enum": ["ssh", "local_sandbox"] },
                    "defaultGpuCount": { "type": "integer", "minimum": 0 },
                    "useProjectAllocations": { "type": "boolean" },
                    "aiOnFailure": { "type": "boolean" },
                    "enabled": { "type": "boolean" }
                },
                "required": ["name", "path"]
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_scan_experiment_scripts".into(),
            description: "Scan one or all enabled experiment sources and enqueue newly discovered scripts/manifests.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "sourceId": { "type": "string", "description": "Optional specific scan source ID; omit to scan all enabled sources." }
                }
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_list_experiments".into(),
            description: "List automated experiment jobs with status, placement, dependencies, retries, and AI diagnosis.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectId": { "type": "string" },
                    "status": { "type": "string", "enum": ["queued", "running", "completed", "failed", "paused", "cancelled", "needs_ai"] }
                }
            }),
            mutating: false,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_create_experiment".into(),
            description: "Create or update an experiment job in the automation queue.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "projectId": { "type": "string" },
                    "workingDirectory": { "type": "string" },
                    "command": { "type": "string" },
                    "scriptPath": { "type": "string" },
                    "executionTarget": { "type": "string", "enum": ["ssh", "local_sandbox"] },
                    "serverId": { "type": "string" },
                    "gpuIndices": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                    "gpuCount": { "type": "integer", "minimum": 0 },
                    "useProjectAllocations": { "type": "boolean" },
                    "priority": { "type": "integer" },
                    "dependsOn": { "type": "array", "items": { "type": "string" } },
                    "maxRetries": { "type": "integer", "minimum": 0 },
                    "aiOnFailure": { "type": "boolean" },
                    "status": { "type": "string", "enum": ["queued", "paused"] }
                },
                "required": ["name", "workingDirectory", "command"]
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_delete_experiment".into(),
            description: "Delete an experiment job from the queue.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_control_experiment".into(),
            description: "Control an experiment job: start_now, pause, resume, retry, or cancel.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "jobId": { "type": "string" },
                    "action": { "type": "string", "enum": ["start_now", "pause", "resume", "retry", "cancel"] }
                },
                "required": ["jobId", "action"]
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_control_experiment_runner".into(),
            description: "Enable/pause the automated experiment scheduler or run an immediate scan+dispatch tick.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["status", "enable", "pause", "tick"] },
                    "includeScan": { "type": "boolean" },
                    "maxConcurrentRuns": { "type": "integer", "minimum": 1, "maximum": 32 },
                    "autoEscalateToAi": { "type": "boolean" }
                },
                "required": ["action"]
            }),
            mutating: true,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_get_experiment_logs".into(),
            description: "Read the tail of stdout/stderr logs for an experiment job.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "jobId": { "type": "string" },
                    "lines": { "type": "integer", "minimum": 20, "maximum": 1000 }
                },
                "required": ["jobId"]
            }),
            mutating: false,
            category: "experiments".into(),
        },
        ToolDefinition {
            name: "racktop_list_ai_providers".into(),
            description: "List configured AI API providers (secrets masked) for automated task understanding and scheduling.".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "ai".into(),
        },
        ToolDefinition {
            name: "racktop_list_ai_tasks".into(),
            description: "List recent AI management task records, tool call traces, and responses.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }),
            mutating: false,
            category: "ai".into(),
        },
        ToolDefinition {
            name: "racktop_dispatch_ai_task".into(),
            description: "Invoke a configured AI provider via API to understand a management goal, diagnose failures, or adjust GPU allocations/experiments.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string" },
                    "providerId": { "type": "string" },
                    "executionMode": { "type": "string", "enum": ["execute", "plan_only"] },
                    "projectId": { "type": "string" },
                    "experimentId": { "type": "string" }
                },
                "required": ["prompt"]
            }),
            mutating: true,
            category: "ai".into(),
        },
        ToolDefinition {
            name: "racktop_launch_managed_run".into(),
            description: "Directly launch a managed command on a remote server with explicit GPU indices.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "serverId": { "type": "string" },
                    "workingDirectory": { "type": "string" },
                    "command": { "type": "string" },
                    "gpuIndices": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                    "projectLogPath": { "type": "string" }
                },
                "required": ["serverId", "workingDirectory", "command"]
            }),
            mutating: true,
            category: "processes".into(),
        },
        ToolDefinition {
            name: "racktop_list_relay_channels".into(),
            description: "List configured offline/SSH-free telemetry relay channels (Private GitHub Repo, GitHub Gist, or HTTPS Endpoint).".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "relay".into(),
        },
        ToolDefinition {
            name: "racktop_save_relay_channel".into(),
            description: "Create or update an offline telemetry relay channel for servers unreachable via direct SSH.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "provider": { "type": "string", "enum": ["github_repo", "github_gist", "http_endpoint"] },
                    "enabled": { "type": "boolean" },
                    "autoFallbackOnSshError": { "type": "boolean" },
                    "pollIntervalSeconds": { "type": "integer", "minimum": 15, "maximum": 600 },
                    "staleAfterSeconds": { "type": "integer", "minimum": 30 },
                    "repoOwner": { "type": "string" },
                    "repoName": { "type": "string" },
                    "branch": { "type": "string" },
                    "pathPrefix": { "type": "string" },
                    "gistId": { "type": "string" },
                    "endpointUrl": { "type": "string" },
                    "tokenEnvVar": { "type": "string" },
                    "serverMappings": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "serverId": { "type": "string" },
                                "serverKey": { "type": "string" }
                            },
                            "required": ["serverId", "serverKey"]
                        }
                    }
                },
                "required": ["name", "provider"]
            }),
            mutating: true,
            category: "relay".into(),
        },
        ToolDefinition {
            name: "racktop_sync_relay_channel".into(),
            description: "Pull compact server telemetry snapshots from an offline relay channel (GitHub Private Repo / Gist / HTTPS) into RackTop.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "channelId": { "type": "string" }
                },
                "required": ["channelId"]
            }),
            mutating: true,
            category: "relay".into(),
        },
        ToolDefinition {
            name: "racktop_push_relay_snapshot".into(),
            description: "Push a compact telemetry snapshot into a relay channel (useful for testing or agent-assisted relay updates).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "channelId": { "type": "string" },
                    "snapshot": { "type": "object" }
                },
                "required": ["channelId", "snapshot"]
            }),
            mutating: true,
            category: "relay".into(),
        },
        ToolDefinition {
            name: "racktop_generate_relay_script".into(),
            description: "Generate a lightweight POSIX shell telemetry push daemon script for a GPU server to sync to the configured relay.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "channelId": { "type": "string" },
                    "serverKey": { "type": "string" }
                },
                "required": ["channelId", "serverKey"]
            }),
            mutating: false,
            category: "relay".into(),
        },
        ToolDefinition {
            name: "racktop_list_agent_accounts".into(),
            description: "List configured Codex and Antigravity multi-account profiles/API keys with remaining quota and metered usage.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "vendor": { "type": "string", "enum": ["codex", "antigravity"] }
                }
            }),
            mutating: false,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_save_agent_account".into(),
            description: "Create or update a Codex or Antigravity agent account (API key, OAuth profile, or local CLI session dir).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "vendor": { "type": "string", "enum": ["codex", "antigravity"] },
                    "authMode": { "type": "string", "enum": ["api_key", "oauth_profile", "local_cli"] },
                    "protocol": { "type": "string", "enum": ["openai_compatible", "anthropic", "gemini"] },
                    "baseUrl": { "type": "string" },
                    "model": { "type": "string" },
                    "usageSource": { "type": "string", "enum": ["local_session_dir", "usage_api", "metered_only"] },
                    "sessionDir": { "type": "string" },
                    "usageApiUrl": { "type": "string" },
                    "apiKey": { "type": "string" },
                    "apiKeyEnvVar": { "type": "string" },
                    "capabilityTags": { "type": "array", "items": { "type": "string" } },
                    "priority": { "type": "integer" },
                    "monthlyBudgetUsd": { "type": "number" },
                    "windowTokenLimit": { "type": "integer" },
                    "enabled": { "type": "boolean" }
                },
                "required": ["name", "vendor", "baseUrl", "model"]
            }),
            mutating: true,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_delete_agent_account".into(),
            description: "Delete a configured Codex or Antigravity agent account.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }),
            mutating: true,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_get_agent_usage_summary".into(),
            description: "Aggregate remaining quota, 5h/7d rate windows, token usage, and estimated USD cost across all Codex and Antigravity accounts.".into(),
            input_schema: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            mutating: false,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_refresh_agent_usage".into(),
            description: "Refresh usage and quota metrics from configured local session directories or usage APIs for one account or all accounts.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "accountId": { "type": "string", "description": "Optional single account ID; omit to refresh all accounts." }
                }
            }),
            mutating: true,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_route_agent_account".into(),
            description: "Select the best Codex or Antigravity account by remaining quota (auto_quota) or validate a manual account selection.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "preferredVendor": { "type": "string", "enum": ["codex", "antigravity"] },
                    "preferredAccountId": { "type": "string" },
                    "routingMode": { "type": "string", "enum": ["auto_quota", "manual"] },
                    "taskRole": { "type": "string" },
                    "minRemainingPercent": { "type": "number" }
                }
            }),
            mutating: false,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_run_agent_dialogue".into(),
            description: "Run Master Agent -> Sub-Agent delegation (master_delegate) or multi-round Codex <-> Antigravity cross-dialogue (peer_dialogue) with automatic quota routing or manual account pinning.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "mode": { "type": "string", "enum": ["master_delegate", "peer_dialogue"] },
                    "routingMode": { "type": "string", "enum": ["auto_quota", "manual"] },
                    "masterAccountId": { "type": "string" },
                    "codexAccountId": { "type": "string" },
                    "antigravityAccountId": { "type": "string" },
                    "projectId": { "type": "string" },
                    "goal": { "type": "string" },
                    "rounds": { "type": "integer" },
                    "subtasks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "targetVendor": { "type": "string", "enum": ["auto", "codex", "antigravity"] },
                                "accountId": { "type": "string" },
                                "instruction": { "type": "string" }
                            },
                            "required": ["title", "instruction"]
                        }
                    }
                },
                "required": ["goal"]
            }),
            mutating: true,
            category: "agents".into(),
        },
        ToolDefinition {
            name: "racktop_list_agent_dialogues".into(),
            description: "List recent Master Agent delegation and Codex <-> Antigravity cross-dialogue sessions.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "limit": { "type": "integer" } }
            }),
            mutating: false,
            category: "agents".into(),
        },
    ]
}

pub fn list_resources() -> Vec<ResourceDefinition> {
    vec![
        ResourceDefinition {
            uri: "racktop://cluster/overview".into(),
            name: "Cluster Overview".into(),
            description: "Aggregated servers, GPUs, projects, allocations, and experiment runner status.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://projects".into(),
            name: "Projects".into(),
            description: "Registered projects, datasets, models, and sync targets.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://allocations".into(),
            name: "Project GPU Allocations".into(),
            description: "Exact server + GPU index allocations per project.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://experiments".into(),
            name: "Experiment Queue".into(),
            description: "Experiment scan sources, runner config, and queued/running/completed jobs.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://ai/tasks".into(),
            name: "AI Management Tasks".into(),
            description: "Recent AI provider dispatch history and tool execution audit trail.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://relays".into(),
            name: "Offline Telemetry Relay Channels".into(),
            description: "Configured GitHub Private Repo / Gist / HTTPS telemetry relay channels for SSH-free sync.".into(),
            mime_type: "application/json".into(),
        },
        ResourceDefinition {
            uri: "racktop://agents".into(),
            name: "Multi-Account Codex & Antigravity Hub".into(),
            description: "Aggregated Codex and Antigravity quota usage, accounts, and Master/Peer dialogue sessions.".into(),
            mime_type: "application/json".into(),
        },
    ]
}

pub fn read_resource(database: &Database, uri: &str) -> Result<Value, String> {
    match uri {
        "racktop://cluster/overview" => build_cluster_overview(database),
        "racktop://projects" => serde_json::to_value(database.list_projects()?)
            .map_err(|error| error.to_string()),
        "racktop://allocations" => serde_json::to_value(
            database.list_project_gpu_allocations(None, None, None)?,
        )
        .map_err(|error| error.to_string()),
        "racktop://experiments" => Ok(json!({
            "runner": database.get_experiment_runner_config()?,
            "sources": database.list_experiment_scan_sources()?,
            "jobs": database.list_experiment_jobs(None, None)?
        })),
        "racktop://ai/tasks" => Ok(json!({
            "providers": database.list_ai_providers()?,
            "tasks": database.list_ai_tasks(30)?
        })),
        "racktop://relays" => serde_json::to_value(database.list_relay_channels()?)
            .map_err(|error| error.to_string()),
        "racktop://agents" => Ok(json!({
            "usage": agent_hub::build_usage_summary(database)?,
            "dialogues": database.list_agent_dialogues(20)?
        })),
        _ => Err(format!("未知资源 URI：{uri}")),
    }
}

pub fn list_prompts() -> Vec<PromptDefinition> {
    vec![
        PromptDefinition {
            name: "plan-gpu-allocation".into(),
            description: "Analyze idle GPUs and existing project allocations to recommend or apply exact (server, GPU index) assignments.".into(),
            arguments: vec![json!({ "name": "projectId", "description": "Optional target project ID", "required": false })],
        },
        PromptDefinition {
            name: "diagnose-experiment".into(),
            description: "Inspect a failed or blocked experiment's logs, dependencies, and GPU placement to recommend recovery.".into(),
            arguments: vec![json!({ "name": "jobId", "description": "Target experiment job ID", "required": true })],
        },
    ]
}

pub fn get_prompt(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "plan-gpu-allocation" => {
            let project_id = args
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or("all projects");
            Ok(json!({
                "description": "Plan optimal project-level GPU allocations.",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Inspect RackTop servers, idle GPUs, and current allocations using racktop_list_idle_gpus and racktop_list_gpu_allocations, then propose or apply conflict-free (serverId, gpuIndex) allocations for {project_id}.")
                    }
                }]
            }))
        }
        "diagnose-experiment" => {
            let job_id = args
                .get("jobId")
                .and_then(Value::as_str)
                .ok_or("缺少参数 jobId")?;
            Ok(json!({
                "description": "Diagnose an experiment failure.",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Read experiment {job_id} details and logs via racktop_list_experiments and racktop_get_experiment_logs, explain the failure root cause, and propose concrete recovery actions.")
                    }
                }]
            }))
        }
        _ => Err(format!("未知 Prompt：{name}")),
    }
}

pub fn build_cluster_overview(database: &Database) -> Result<Value, String> {
    let servers = database.list_servers()?;
    let snapshots = database.list_latest_snapshots()?;
    let projects = database.list_projects()?;
    let allocations = database.list_project_gpu_allocations(None, None, None)?;
    let runner = database.get_experiment_runner_config()?;
    let sources = database.list_experiment_scan_sources()?;
    let jobs = database.list_experiment_jobs(None, None)?;
    let providers = database.list_ai_providers()?;
    let agent_usage = agent_hub::build_usage_summary(database)?;

    let total_gpus: usize = snapshots.iter().map(|snap| snap.gpus.len()).sum();
    let active_allocations = allocations.iter().filter(|a| a.status == "active").count();
    let running_experiments = jobs.iter().filter(|j| j.status == "running").count();
    let queued_experiments = jobs.iter().filter(|j| j.status == "queued").count();
    let needs_ai_experiments = jobs.iter().filter(|j| j.status == "needs_ai").count();

    Ok(json!({
        "summary": {
            "serverCount": servers.len(),
            "onlineServerCount": servers.iter().filter(|s| s.status == "online").count(),
            "totalGpus": total_gpus,
            "projectCount": projects.iter().filter(|p| p.kind == "project").count(),
            "activeGpuAllocations": active_allocations,
            "experimentScanSources": sources.len(),
            "runningExperiments": running_experiments,
            "queuedExperiments": queued_experiments,
            "needsAiExperiments": needs_ai_experiments,
            "aiProviderCount": providers.iter().filter(|p| p.enabled).count(),
            "agentAccountCount": agent_usage.accounts.len(),
            "experimentRunnerEnabled": runner.enabled
        },
        "servers": servers,
        "snapshots": snapshots,
        "projects": projects,
        "allocations": allocations,
        "experimentRunner": runner,
        "experiments": jobs,
        "aiProviders": providers,
        "agentUsage": agent_usage
    }))
}

pub fn execute_tool<'a>(
    database: &'a Database,
    tool_name: &'a str,
    arguments: Value,
    allow_write: bool,
    recursion_depth: u8,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>> {
    Box::pin(async move {
        let def = list_tool_definitions()
            .into_iter()
            .find(|item| item.name == tool_name)
            .ok_or_else(|| format!("未知工具：{tool_name}"))?;
        if def.mutating && !allow_write {
            return Err(format!("当前接口处于只读模式，禁止调用写工具：{tool_name}"));
        }

        match tool_name {
            "racktop_get_cluster_overview" => build_cluster_overview(database),
            "racktop_list_servers" => {
                serde_json::to_value(database.list_servers()?).map_err(|e| e.to_string())
            }
            "racktop_get_server_snapshot" => {
                let server_id = arguments
                    .get("serverId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 serverId")?;
                let refresh = arguments
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if refresh {
                    let server = database.get_server(server_id)?;
                    let password = if server.auth_method == "password" {
                        database.get_password(server_id, false).unwrap_or(None)
                    } else {
                        None
                    };
                    let collected = collector::collect_with_password_detailed(
                        &server,
                        password.as_deref(),
                        true,
                        false,
                        "agent-api",
                    )
                    .await?;
                    database.update_status(
                        server_id,
                        &collected.snapshot.status,
                        collected.snapshot.nvidia_message.as_deref(),
                        Some(collected.snapshot.timestamp),
                    )?;
                    let _ = database.save_snapshot(&collected.snapshot);
                    return serde_json::to_value(collected.snapshot).map_err(|e| e.to_string());
                }
                let snapshot = database
                    .list_latest_snapshots()?
                    .into_iter()
                    .find(|snap| snap.server_id == server_id)
                    .ok_or_else(|| format!("服务器 {server_id} 暂无快照数据"))?;
                serde_json::to_value(snapshot).map_err(|e| e.to_string())
            }
            "racktop_list_idle_gpus" => {
                let min_free_gb = arguments
                    .get("minFreeMemoryGb")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let server_filter = arguments.get("serverId").and_then(Value::as_str);
                let exclude_allocated = arguments
                    .get("excludeAllocated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let servers: HashMap<String, String> = database
                    .list_servers()?
                    .into_iter()
                    .map(|s| (s.id, s.name))
                    .collect();
                let projects: HashMap<String, String> = database
                    .list_projects()?
                    .into_iter()
                    .map(|p| (p.id, p.name))
                    .collect();
                let allocations =
                    database.list_project_gpu_allocations(None, server_filter, Some("active"))?;
                let snapshots = database.list_latest_snapshots()?;

                let mut items = Vec::new();
                for snap in snapshots {
                    if let Some(sid) = server_filter {
                        if snap.server_id != sid {
                            continue;
                        }
                    }
                    for gpu in snap.gpus {
                        let free_gb = (gpu.memory_total_mb - gpu.memory_used_mb).max(0.0) / 1024.0;
                        if free_gb < min_free_gb {
                            continue;
                        }
                        let matching_allocs: Vec<Value> = allocations
                            .iter()
                            .filter(|a| a.server_id == snap.server_id && a.gpu_index == gpu.index)
                            .map(|a| {
                                json!({
                                    "allocationId": a.id,
                                    "projectId": a.project_id,
                                    "projectName": projects.get(&a.project_id),
                                    "mode": a.mode,
                                    "priority": a.priority
                                })
                            })
                            .collect();
                        let has_exclusive = allocations.iter().any(|a| {
                            a.server_id == snap.server_id
                                && a.gpu_index == gpu.index
                                && a.mode == "exclusive"
                        });
                        if exclude_allocated && has_exclusive {
                            continue;
                        }
                        let idle = gpu.utilization <= 15.0
                            && (gpu.memory_total_mb <= 0.0
                                || gpu.memory_used_mb / gpu.memory_total_mb <= 0.15);
                        items.push(json!({
                            "serverId": snap.server_id,
                            "serverName": servers.get(&snap.server_id).cloned().unwrap_or_else(|| snap.hostname.clone()),
                            "gpuIndex": gpu.index,
                            "gpuUuid": gpu.uuid,
                            "gpuName": gpu.name,
                            "utilization": gpu.utilization,
                            "memoryUsedMb": gpu.memory_used_mb,
                            "memoryTotalMb": gpu.memory_total_mb,
                            "freeMemoryGb": (free_gb * 10.0).round() / 10.0,
                            "idle": idle,
                            "allocations": matching_allocs
                        }));
                    }
                }
                Ok(json!({ "gpus": items }))
            }
            "racktop_list_projects" => {
                let kind = arguments.get("kind").and_then(Value::as_str);
                let projects: Vec<_> = database
                    .list_projects()?
                    .into_iter()
                    .filter(|p| kind.is_none_or(|k| p.kind == k))
                    .collect();
                let allocations = database.list_project_gpu_allocations(None, None, None)?;
                let enriched: Vec<Value> = projects
                    .into_iter()
                    .map(|project| {
                        let project_allocs: Vec<_> = allocations
                            .iter()
                            .filter(|a| a.project_id == project.id)
                            .cloned()
                            .collect();
                        let mut val = serde_json::to_value(project).unwrap_or_else(|_| json!({}));
                        if let Some(obj) = val.as_object_mut() {
                            obj.insert(
                                "gpuAllocations".into(),
                                serde_json::to_value(project_allocs).unwrap_or_else(|_| json!([])),
                            );
                        }
                        val
                    })
                    .collect();
                Ok(Value::Array(enriched))
            }
            "racktop_save_project" => {
                let draft: ProjectDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("项目参数无效：{error}"))?;
                let saved = database.save_project(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_sync_project" => {
                let project_id = arguments
                    .get("projectId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 projectId")?;
                let target_server_id = arguments
                    .get("targetServerId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 targetServerId")?;
                let force = arguments
                    .get("force")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let project = database.get_project(project_id)?;
                let result = project_sync::sync(database, &project, target_server_id, force).await?;
                serde_json::to_value(result).map_err(|e| e.to_string())
            }
            "racktop_list_gpu_allocations" => {
                let project_id = arguments.get("projectId").and_then(Value::as_str);
                let server_id = arguments.get("serverId").and_then(Value::as_str);
                let status = arguments.get("status").and_then(Value::as_str);
                let allocations =
                    database.list_project_gpu_allocations(project_id, server_id, status)?;
                let servers: HashMap<String, String> = database
                    .list_servers()?
                    .into_iter()
                    .map(|s| (s.id, s.name))
                    .collect();
                let projects: HashMap<String, String> = database
                    .list_projects()?
                    .into_iter()
                    .map(|p| (p.id, p.name))
                    .collect();
                let snapshots: HashMap<String, crate::models::Snapshot> = database
                    .list_latest_snapshots()?
                    .into_iter()
                    .map(|s| (s.server_id.clone(), s))
                    .collect();
                let enriched: Vec<Value> = allocations
                    .into_iter()
                    .map(|alloc| {
                        let live_gpu = snapshots
                            .get(&alloc.server_id)
                            .and_then(|snap| snap.gpus.iter().find(|g| g.index == alloc.gpu_index));
                        let mut val = serde_json::to_value(&alloc).unwrap_or_else(|_| json!({}));
                        if let Some(obj) = val.as_object_mut() {
                            obj.insert(
                                "projectName".into(),
                                json!(projects.get(&alloc.project_id)),
                            );
                            obj.insert(
                                "serverName".into(),
                                json!(servers.get(&alloc.server_id)),
                            );
                            obj.insert("liveGpu".into(), json!(live_gpu));
                        }
                        val
                    })
                    .collect();
                Ok(Value::Array(enriched))
            }
            "racktop_check_gpu_allocation_conflicts" => {
                let server_id = arguments
                    .get("serverId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 serverId")?;
                let gpu_index = arguments
                    .get("gpuIndex")
                    .and_then(Value::as_u64)
                    .ok_or("缺少参数 gpuIndex")? as u32;
                let mode = arguments
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("exclusive");
                let project_id = arguments.get("projectId").and_then(Value::as_str);
                let exclude_id = arguments.get("excludeAllocationId").and_then(Value::as_str);
                let conflicts = database.check_gpu_allocation_conflicts(
                    server_id,
                    gpu_index,
                    mode,
                    exclude_id,
                    project_id,
                )?;
                Ok(json!({
                    "hasConflict": !conflicts.is_empty(),
                    "conflicts": conflicts
                }))
            }
            "racktop_create_gpu_allocation" => {
                let mut draft: ProjectGpuAllocationDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("显卡分配参数无效：{error}"))?;
                if draft.assigned_by.is_none() {
                    draft.assigned_by = Some("agent:mcp".into());
                }
                let saved = database.save_project_gpu_allocation(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_update_gpu_allocation" => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 id")?;
                let existing = database.get_project_gpu_allocation(id)?;
                let draft = ProjectGpuAllocationDraft {
                    id: Some(existing.id),
                    project_id: arguments
                        .get("projectId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or(existing.project_id),
                    server_id: arguments
                        .get("serverId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or(existing.server_id),
                    gpu_index: arguments
                        .get("gpuIndex")
                        .and_then(Value::as_u64)
                        .map(|v| v as u32)
                        .unwrap_or(existing.gpu_index),
                    gpu_uuid: arguments
                        .get("gpuUuid")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or(existing.gpu_uuid),
                    gpu_name: arguments
                        .get("gpuName")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or(existing.gpu_name),
                    mode: arguments
                        .get("mode")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or(existing.mode),
                    status: Some(
                        arguments
                            .get("status")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or(existing.status),
                    ),
                    priority: Some(
                        arguments
                            .get("priority")
                            .and_then(Value::as_i64)
                            .map(|v| v as i32)
                            .unwrap_or(existing.priority),
                    ),
                    assigned_by: Some(
                        arguments
                            .get("assignedBy")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or(existing.assigned_by),
                    ),
                    note: if arguments.get("note").is_some() {
                        arguments
                            .get("note")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    } else {
                        existing.note
                    },
                    force_reassign: arguments
                        .get("forceReassign")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                let saved = database.save_project_gpu_allocation(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_delete_gpu_allocation" => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 id")?;
                database.delete_project_gpu_allocation(id)?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            "racktop_list_experiment_scan_sources" => {
                serde_json::to_value(database.list_experiment_scan_sources()?)
                    .map_err(|e| e.to_string())
            }
            "racktop_save_experiment_scan_source" => {
                let draft: ExperimentScanSourceDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("扫描源参数无效：{error}"))?;
                let saved = database.save_experiment_scan_source(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_scan_experiment_scripts" => {
                if let Some(source_id) = arguments.get("sourceId").and_then(Value::as_str) {
                    let result = experiments::scan_source(database, source_id).await?;
                    return serde_json::to_value(result).map_err(|e| e.to_string());
                }
                let sources = database.list_experiment_scan_sources()?;
                let mut results = Vec::new();
                for source in sources.into_iter().filter(|item| item.enabled) {
                    match experiments::scan_source(database, &source.id).await {
                        Ok(res) => results.push(json!(res)),
                        Err(err) => {
                            results.push(json!({ "sourceId": source.id, "error": err }));
                        }
                    }
                }
                Ok(json!({ "results": results }))
            }
            "racktop_list_experiments" => {
                let project_id = arguments.get("projectId").and_then(Value::as_str);
                let status = arguments.get("status").and_then(Value::as_str);
                serde_json::to_value(database.list_experiment_jobs(project_id, status)?)
                    .map_err(|e| e.to_string())
            }
            "racktop_create_experiment" => {
                let draft: ExperimentJobDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("实验任务参数无效：{error}"))?;
                let saved = database.save_experiment_job(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_delete_experiment" => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 id")?;
                database.delete_experiment_job(id)?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            "racktop_control_experiment" => {
                let job_id = arguments
                    .get("jobId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 jobId")?;
                let action = arguments
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 action")?;
                let job = experiments::control_experiment_job(database, job_id, action).await?;
                serde_json::to_value(job).map_err(|e| e.to_string())
            }
            "racktop_control_experiment_runner" => {
                let action = arguments
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 action")?;
                let mut config: ExperimentRunnerConfig =
                    database.get_experiment_runner_config()?;
                if let Some(max_c) = arguments.get("maxConcurrentRuns").and_then(Value::as_u64) {
                    config.max_concurrent_runs = max_c as u32;
                }
                if let Some(auto_ai) = arguments.get("autoEscalateToAi").and_then(Value::as_bool) {
                    config.auto_escalate_to_ai = auto_ai;
                }
                match action {
                    "status" => serde_json::to_value(config).map_err(|e| e.to_string()),
                    "enable" => {
                        config.enabled = true;
                        let saved = database.save_experiment_runner_config(&config)?;
                        serde_json::to_value(saved).map_err(|e| e.to_string())
                    }
                    "pause" => {
                        config.enabled = false;
                        let saved = database.save_experiment_runner_config(&config)?;
                        serde_json::to_value(saved).map_err(|e| e.to_string())
                    }
                    "tick" => {
                        let include_scan = arguments
                            .get("includeScan")
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        let allow_escalate = recursion_depth == 0;
                        let report =
                            experiments::tick_once(database, include_scan, allow_escalate).await?;
                        serde_json::to_value(report).map_err(|e| e.to_string())
                    }
                    _ => Err(format!("不支持的调度器动作：{action}")),
                }
            }
            "racktop_get_experiment_logs" => {
                let job_id = arguments
                    .get("jobId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 jobId")?;
                let lines = arguments
                    .get("lines")
                    .and_then(Value::as_u64)
                    .unwrap_or(120) as u32;
                let logs = experiments::read_experiment_log(database, job_id, lines).await?;
                Ok(json!({ "jobId": job_id, "logs": logs }))
            }
            "racktop_list_ai_providers" => {
                serde_json::to_value(database.list_ai_providers()?).map_err(|e| e.to_string())
            }
            "racktop_list_ai_tasks" => {
                let limit = arguments.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                serde_json::to_value(database.list_ai_tasks(limit)?).map_err(|e| e.to_string())
            }
            "racktop_dispatch_ai_task" => {
                let mut req: AiDispatchRequest = serde_json::from_value(arguments)
                    .map_err(|error| format!("AI 调度参数无效：{error}"))?;
                if req.trigger.is_none() {
                    req.trigger = Some("mcp".into());
                }
                let task = ai_manager::dispatch_ai_task(database, req, recursion_depth + 1).await?;
                serde_json::to_value(task).map_err(|e| e.to_string())
            }
            "racktop_launch_managed_run" => {
                let server_id = arguments
                    .get("serverId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 serverId")?;
                let working_directory = arguments
                    .get("workingDirectory")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 workingDirectory")?;
                let command = arguments
                    .get("command")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 command")?;
                let gpu_indices: Vec<u32> = arguments
                    .get("gpuIndices")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| item.as_u64().map(|v| v as u32))
                            .collect()
                    })
                    .unwrap_or_default();
                let unique: HashSet<u32> = gpu_indices.iter().copied().collect();
                if unique.len() != gpu_indices.len() {
                    return Err("gpuIndices 不能包含重复显卡号".into());
                }
                let project_log_path = arguments.get("projectLogPath").and_then(Value::as_str);
                let server = database.get_server(server_id)?;
                let password = if server.auth_method == "password" {
                    database.get_password(server_id, false).unwrap_or(None)
                } else {
                    None
                };
                let run_id = format!("agent-{}", Uuid::new_v4().simple());
                let launched = collector::launch_managed_run(
                    &server,
                    password.as_deref(),
                    &run_id,
                    working_directory,
                    command,
                    &gpu_indices,
                    project_log_path,
                    "nvidia",
                )
                .await?;
                Ok(json!({
                    "runId": run_id,
                    "pid": launched.pid,
                    "logPath": launched.log_path
                }))
            }
            "racktop_list_relay_channels" => {
                serde_json::to_value(database.list_relay_channels()?).map_err(|e| e.to_string())
            }
            "racktop_save_relay_channel" => {
                let draft: RelayChannelDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("中继通道参数无效：{error}"))?;
                let saved = database.save_relay_channel(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_sync_relay_channel" => {
                let channel_id = arguments
                    .get("channelId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 channelId")?;
                let result = relay::sync_channel(database, channel_id).await?;
                serde_json::to_value(result).map_err(|e| e.to_string())
            }
            "racktop_push_relay_snapshot" => {
                let channel_id = arguments
                    .get("channelId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 channelId")?;
                let snapshot_val = arguments
                    .get("snapshot")
                    .cloned()
                    .ok_or("缺少参数 snapshot")?;
                let snapshot: CompactRelaySnapshot = serde_json::from_value(snapshot_val)
                    .map_err(|error| format!("中继快照格式无效：{error}"))?;
                relay::push_snapshot_to_channel(database, channel_id, &snapshot).await?;
                Ok(json!({ "pushed": true, "channelId": channel_id, "serverKey": snapshot.server_key }))
            }
            "racktop_generate_relay_script" => {
                let channel_id = arguments
                    .get("channelId")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 channelId")?;
                let server_key = arguments
                    .get("serverKey")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 serverKey")?;
                let channel = database.get_relay_channel(channel_id)?;
                let bundle = relay::generate_relay_agent_script(&channel, server_key)?;
                serde_json::to_value(bundle).map_err(|e| e.to_string())
            }
            "racktop_list_agent_accounts" => {
                let vendor = arguments.get("vendor").and_then(Value::as_str);
                serde_json::to_value(database.list_agent_accounts(vendor)?)
                    .map_err(|e| e.to_string())
            }
            "racktop_save_agent_account" => {
                let draft: AgentAccountDraft = serde_json::from_value(arguments)
                    .map_err(|error| format!("Agent 账号参数无效：{error}"))?;
                let saved = database.save_agent_account(draft)?;
                serde_json::to_value(saved).map_err(|e| e.to_string())
            }
            "racktop_delete_agent_account" => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("缺少参数 id")?;
                database.delete_agent_account(id)?;
                Ok(json!({ "deleted": true, "id": id }))
            }
            "racktop_get_agent_usage_summary" => {
                let summary = agent_hub::build_usage_summary(database)?;
                serde_json::to_value(summary).map_err(|e| e.to_string())
            }
            "racktop_refresh_agent_usage" => {
                if let Some(account_id) = arguments.get("accountId").and_then(Value::as_str) {
                    let updated =
                        agent_hub::refresh_agent_account_usage(database, account_id).await?;
                    return serde_json::to_value(updated).map_err(|e| e.to_string());
                }
                let summary = agent_hub::refresh_all_agent_usage(database).await?;
                serde_json::to_value(summary).map_err(|e| e.to_string())
            }
            "racktop_route_agent_account" => {
                let req: AgentRouteRequest = serde_json::from_value(arguments)
                    .map_err(|error| format!("路由参数无效：{error}"))?;
                let decision = agent_hub::route_agent_account(database, &req)?;
                serde_json::to_value(decision).map_err(|e| e.to_string())
            }
            "racktop_run_agent_dialogue" => {
                let req: AgentDialogueRequest = serde_json::from_value(arguments)
                    .map_err(|error| format!("Agent 对话参数无效：{error}"))?;
                let session = agent_hub::run_agent_dialogue(database, req).await?;
                serde_json::to_value(session).map_err(|e| e.to_string())
            }
            "racktop_list_agent_dialogues" => {
                let limit = arguments.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                serde_json::to_value(database.list_agent_dialogues(limit)?)
                    .map_err(|e| e.to_string())
            }
            _ => Err(format!("未知工具：{tool_name}")),
        }
    })
}
