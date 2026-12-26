//! The scenarios through the HTTP API, including processes which end at each step.

use pinohub_sync_core::testing::HttpMemoryServer;

pinohub_sync_core::sync_scenarios!(HttpMemoryServer::start());
