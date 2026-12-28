#!/usr/bin/env node
import { createEnterpriseServer } from "./app.mjs";

const port = Number(process.env.PORT ?? "8787");
const host = process.env.HOST ?? "127.0.0.1";
const { server, adminToken, publicKeyHex } = createEnterpriseServer({
  masterKey: process.env.UPSTREAM_MASTER_KEY,
  adminToken: process.env.ADMIN_TOKEN,
});

server.listen(port, host, () => {
  console.log(`[rh-enterprise-server] listening on http://${host}:${port}`);
  console.log(`[rh-enterprise-server] ed25519 public_key_hex=${publicKeyHex}`);
  if (!process.env.ADMIN_TOKEN) {
    console.log(`[rh-enterprise-server] generated ephemeral ADMIN_TOKEN=${adminToken}`);
  }
});
