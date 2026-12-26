//! The scenarios against the server in memory.

use pinohub_sync_core::testing::MemoryServer;

pinohub_sync_core::sync_scenarios!(MemoryServer::start());
