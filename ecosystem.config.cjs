module.exports = {
  apps: [
    {
      name: "jukebot",
      script: "./target/release/jukebot",
      args: "--config config.toml",
      cwd: __dirname,
      interpreter: "none",
      autorestart: true,
      max_restarts: 10,
      min_uptime: "10s",
      restart_delay: 5000,
      env: {
        RUST_LOG: "info",
        // Opsional: atau set via shell sebelum `pm2 start ecosystem.config.cjs --update-env`
        // JUKEBOT_AUTH_PASSWORD: "",
      },
    },
  ],
};
