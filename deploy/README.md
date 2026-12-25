<p align="center"><img width="160" src="../docs/assets/mascot.webp" alt="Callio 的角色" /></p>

<h1 align="center">用 Docker 部署</h1>

需要一台装有 Docker（含 Compose）的 x86-64 Linux 服务器。镜像已经构建好，服务器上不用编译，也不用下载源码。

```sh
mkdir callio && cd callio
curl -fsSLO https://raw.githubusercontent.com/elysion-labs/callio/main/deploy/compose.yaml
curl -fsSL https://raw.githubusercontent.com/elysion-labs/callio/main/deploy/.env.example -o .env
nano .env    # 填写 CALLIO_HOST：大家能访问到的域名或 IP
docker compose up -d
docker compose logs server
```

日志里有一个 `callio://` 链接，把它粘贴到 Callio 里创建所有者账号。

- **防火墙：** 放行 UDP 7340（或 `CALLIO_PORT`），云服务器还要在安全组里放行。Callio 不使用 TCP，不需要反向代理和证书。
- **更新：** `docker compose pull && docker compose up -d`。先更新服务器，再更新应用。协议版本变化时，所有人的应用都要更新。
- **忘记密码：** `docker compose exec server callio-server reset-password 名字 /data`，会显示一个新密码。其他成员也可以由管理员在应用里重置。
- **备份：** 证书、密钥和账号都在 `callio_data` 卷里。证书丢失后所有人都要重新添加服务器，请妥善保管备份：

  ```sh
  docker compose stop
  docker run --rm -v callio_data:/data -v "$PWD":/backup debian:trixie-slim tar czf /backup/callio-data.tar.gz -C /data .
  docker compose start
  ```

- **域名：** 加一条指向服务器的 A 记录，不要开启 CDN 代理，也不要加 AAAA 记录（服务器只监听 IPv4）。
- **从源码构建：** ARM 服务器或改过代码时使用，编译大约需要 2 GB 内存。克隆仓库，在 `deploy` 目录填好 `.env`，然后运行 `docker compose -f compose.yaml -f compose.build.yaml up -d --build`。
- **停止：** `docker compose down`。加上 `-v` 会删除所有数据。
