# SSL 证书目录

本目录存放 `passwordManageServerRust` 的 HTTPS 证书和私钥。

**不要把真实证书提交到 Git。** 首次部署或到期后，用 openssl 自签生成：

```powershell
# 1. 生成 CA 私钥和证书（只做一次）
openssl genrsa -out ca.key 2048
openssl req -x509 -new -nodes -key ca.key -sha256 -days 3650 -out ca.crt -subj "/CN=Toolbox CA"

# 2. 生成服务器证书（部署时替换 host 和 IP）
openssl genrsa -out server.key 2048
openssl req -new -key server.key -out server.csr -subj "/CN=your-domain.com"
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -out server.crt -days 365 -sha256
del server.csr
```

然后在 `conf/sysConf.toml` 里指定：
```toml
certificate_file = "./crt/server.crt"
private_key_file = "./crt/server.key"
```
