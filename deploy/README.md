<p align="center"><img width="160" src="../docs/assets/mascot.webp" alt="Callio 的角色" /></p>

<h1 align="center">用 Docker 部署</h1>

需要一台装有 Docker（含 Compose）的 Linux 服务器。第一次构建大约需要 2 GB 内存。

```sh
git clone https://github.com/elysion-labs/callio && cd callio/deploy
cp .env.example .env    # 填写 CALLIO_HOST：大家能访问到的域名或 IP
docker compose up -d --build
docker compose logs server
```

日志里有一个 `callio://` 链接，把它粘贴到 Callio 里创建所有者账号。

- **防火墙：** 放行 UDP 7340（或 `CALLIO_PORT`），云服务器还要在安全组里放行。Callio 不使用 TCP，不需要反向代理和证书。
- **更新：** `git pull && docker compose up -d --build`。协议版本变化时，所有人的应用也要更新。
- **备份：** 证书、密钥和账号都在 `callio_data` 卷里。证书丢失后所有人都要重新添加服务器，请妥善保管备份：

  ```sh
  docker compose stop
  docker run --rm -v callio_data:/data -v "$PWD":/backup debian:trixie-slim tar czf /backup/callio-data.tar.gz -C /data .
  docker compose start
  ```

- **停止：** `docker compose down`。加上 `-v` 会删除所有数据。
