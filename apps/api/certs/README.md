# Bundled GSMA / eSIM CI Root Certificates

This directory contains **public** X.509 Certificate Issuer (CI) root certificates used by `linklan-agent` (`apps/api/src/esim/smdp.rs`) to verify GSMA SGP.22 SM-DP+ TLS servers over cellular or local transport where Android's system CA store is unavailable to the static `musl` binary. The same five certificates are embedded as base64 in `apps/ios/Core/Networking/SmdpClient.swift`.

No private keys are stored in this directory.

| File | Subject | Valid From (GMT) | Valid To (GMT) | Size | SHA-256 Fingerprint |
| :--- | :--- | :--- | :--- | ---: | :--- |
| `oiste-gsma-ci-g1.der` | `C=CH, O=OISTE Foundation, CN=OISTE GSMA CI G1` | `2024-01-16 23:17:39` | `2059-01-07 23:17:38` | 507 B | `9C:9F:A2:E9:46:02:C2:60:13:71:22:D9:70:4D:79:99:3A:6E:F6:D0:67:CE:09:99:EC:2F:4C:10:9D:D7:A1:A2` |
| `gsma-rsp2-root-ci1.der` | `O=GSM Association, CN=GSM Association - RSP2 Root CI1` | `2017-02-22 00:00:00` | `2052-02-21 23:59:59` | 589 B | `5E:3E:91:FD:45:43:27:C3:AF:5D:32:A7:A7:3B:BC:59:FE:43:AA:7D:85:FD:32:D5:DB:44:42:3F:80:A5:6B:B3` |
| `entrust-esim-ca.der` | `C=US, O=Entrust, Inc., OU=See www.entrust.net/legal-terms, OU=(c) 2016 Entrust, Inc. - for authorized use only, CN=Entrust eSIM Certification Authority` | `2016-11-16 16:04:02` | `2051-10-16 16:34:02` | 748 B | `94:45:7E:18:5C:70:59:DD:D4:84:FB:A8:7F:86:D1:0C:2E:E8:9E:95:57:19:82:C4:DF:3D:E6:7E:8F:52:00:7C` |
| `mc4-ot-root-ci-v1.der` | `C=FR, O=OBERTHUR TECHNOLOGIES, OU=TELECOM, CN=MC4 OT ROOT CI v1` | `2016-11-15 00:00:01` | `2046-11-08 23:59:59` | 574 B | `36:E6:BC:23:AE:1A:A6:85:BD:7B:C5:07:15:B5:92:76:87:81:C9:51:DA:21:6C:3F:C8:3D:9C:58:F2:AB:F4:B7` |
| `gd-subman-v4-2-ci.der` | `CN= SubMan V4.2 CI Google Pixel, O=Giesecke and Devrient GmbH, OU=Mobile Security, C=DE` | `2017-05-10 00:00:00` | `2027-05-10 00:00:00` | 621 B | `2C:E2:D6:78:7F:3B:64:11:B8:9E:67:5E:7E:B3:E8:7F:88:17:9B:F5:B0:8A:6E:C7:8D:95:A6:16:77:00:C7:8B` |

## Notes & Provenance

- These are public GSMA RSP2 / SGP.22 ecosystem root/CI certificates distributed for eSIM SM-DP+ interoperability.
- **`entrust-esim-ca.der`** includes an organizational unit string referencing `www.entrust.net/legal-terms` and `"for authorized use only"`. Downstream redistributors should review Entrust's terms; operators can alternatively supply additional DER certificates at runtime via `<data_dir>/certs/*.der`.
- **`gd-subman-v4-2-ci.der`** expires on **May 10, 2027 GMT** and should be reviewed or retired before that date.
- When updating or adding certificates here, keep the base64 mirror in `apps/ios/Core/Networking/SmdpClient.swift` in sync and update this table and [`THIRD_PARTY_NOTICES.md`](../../../THIRD_PARTY_NOTICES.md).
