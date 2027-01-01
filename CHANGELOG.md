# Changelog

## [0.24.0](https://github.com/noahdgrant/nightshift/compare/v0.23.1...v0.24.0) (2027-01-01)


### Features

* **cli:** a factory verifier checks a finding as the framework's does ([#1542](https://github.com/noahdgrant/nightshift/issues/1542)) ([a170595](https://github.com/noahdgrant/nightshift/commit/a170595e0eda9181fae4e6511f3adda17b589ee4)), refs [#1532](https://github.com/noahdgrant/nightshift/issues/1532)
* **cli:** a hook has every post of a session say that an agent wrote it ([#1567](https://github.com/noahdgrant/nightshift/issues/1567)) ([5911920](https://github.com/noahdgrant/nightshift/commit/5911920a0c261f9ff42a782fe62610f5b7c99948)), refs [#1554](https://github.com/noahdgrant/nightshift/issues/1554)
* **cli:** a person approves a merge in another repository from the chat ([#1528](https://github.com/noahdgrant/nightshift/issues/1528)) ([a049a78](https://github.com/noahdgrant/nightshift/commit/a049a7813457e6a8f0bf8ef3b2a3fe0d16b351ab)), refs [#1527](https://github.com/noahdgrant/nightshift/issues/1527)
* **cli:** a person authorizes a release's merge from the chat ([#1604](https://github.com/noahdgrant/nightshift/issues/1604)) ([ef6a20a](https://github.com/noahdgrant/nightshift/commit/ef6a20a8853da2795fbf1f31ffc8b5684c048201)), refs [#1603](https://github.com/noahdgrant/nightshift/issues/1603)
* **cli:** every review follows [review], by default one reviewer and one verifier ([#1553](https://github.com/noahdgrant/nightshift/issues/1553)) ([47e82ab](https://github.com/noahdgrant/nightshift/commit/47e82abd0c262d31dc8dd1f1a10e59261a0a47e9)), refs [#1533](https://github.com/noahdgrant/nightshift/issues/1533)
* **cli:** ns init sets up the Rust language pack ([#1572](https://github.com/noahdgrant/nightshift/issues/1572)) ([911546b](https://github.com/noahdgrant/nightshift/commit/911546b1e83dff0f9d11aff3d074f9a2c652d282)), refs [#1556](https://github.com/noahdgrant/nightshift/issues/1556)
* **cli:** ns pin set lists the lints a language pack has gained ([#1573](https://github.com/noahdgrant/nightshift/issues/1573)) ([882c1a0](https://github.com/noahdgrant/nightshift/commit/882c1a0fa27f9483402054e4261adc932c3a3141)), refs [#1557](https://github.com/noahdgrant/nightshift/issues/1557)
* **cli:** the review's before and after runs are shown in the change request ([#1540](https://github.com/noahdgrant/nightshift/issues/1540)) ([2371da8](https://github.com/noahdgrant/nightshift/commit/2371da82297d3f1257d91ba82fa1c4fdcc3c4fc4)), refs [#1537](https://github.com/noahdgrant/nightshift/issues/1537)
* **cli:** the Rust language pack finds an error dropped with .ok() ([#1598](https://github.com/noahdgrant/nightshift/issues/1598)) ([fc9c61d](https://github.com/noahdgrant/nightshift/commit/fc9c61d6416f24d443aff245e3a8745c54cccd60)), refs [#1597](https://github.com/noahdgrant/nightshift/issues/1597)
* **skills:** a change request shows evidence that the change works ([#1539](https://github.com/noahdgrant/nightshift/issues/1539)) ([6ebdae8](https://github.com/noahdgrant/nightshift/commit/6ebdae8bf560f1659b3dc3014da74a97e25ec89a)), refs [#1536](https://github.com/noahdgrant/nightshift/issues/1536)
* **skills:** ns-design-permission starts from the model an app needs ([#1562](https://github.com/noahdgrant/nightshift/issues/1562)) ([457064b](https://github.com/noahdgrant/nightshift/commit/457064b1273fa044a9a2602ade758994b00ba882)), refs [#1248](https://github.com/noahdgrant/nightshift/issues/1248)
* **skills:** ns-design-release chooses and builds how a project is released ([#1587](https://github.com/noahdgrant/nightshift/issues/1587)) ([11b0c4f](https://github.com/noahdgrant/nightshift/commit/11b0c4f5124bb00c6a75c93914502a4ef3fb951b)), refs [#1582](https://github.com/noahdgrant/nightshift/issues/1582)
* **skills:** slow checks have a quick set for a machine and jobs for CI ([#1534](https://github.com/noahdgrant/nightshift/issues/1534)) ([ac93e4d](https://github.com/noahdgrant/nightshift/commit/ac93e4d259ae9741fe08c8df35d1931ae7bbf5c4)), refs [#1530](https://github.com/noahdgrant/nightshift/issues/1530)
* **skills:** the reviewer checks its own findings before it reports them ([#1541](https://github.com/noahdgrant/nightshift/issues/1541)) ([956930d](https://github.com/noahdgrant/nightshift/commit/956930de9700300de64c2cdf4377590675e07ac4)), refs [#1531](https://github.com/noahdgrant/nightshift/issues/1531)


### Bug Fixes

* **cli:** a command waits while another unit's workspace is being created ([#1538](https://github.com/noahdgrant/nightshift/issues/1538)) ([8c677ed](https://github.com/noahdgrant/nightshift/commit/8c677ed9b956a55237b6ac6cc1f90b4ab69679a1)), refs [#1535](https://github.com/noahdgrant/nightshift/issues/1535)
* **cli:** a new unit starts from the remote's base branch ([#1602](https://github.com/noahdgrant/nightshift/issues/1602)) ([e0bc313](https://github.com/noahdgrant/nightshift/commit/e0bc313d0369ad21b59d9ba1d723134cb34e1653)), refs [#1588](https://github.com/noahdgrant/nightshift/issues/1588)
* **cli:** a stopped retrospective is not logged as skipped ([#1601](https://github.com/noahdgrant/nightshift/issues/1601)) ([f0f404b](https://github.com/noahdgrant/nightshift/commit/f0f404beb3f62f35dc9bfc71babe81f2e9ccb4f4)), refs [#1600](https://github.com/noahdgrant/nightshift/issues/1600)
* **cli:** a wrong position in a list or text cannot crash ns ([#1571](https://github.com/noahdgrant/nightshift/issues/1571)) ([bf2c763](https://github.com/noahdgrant/nightshift/commit/bf2c763c6755e7c1d430938ccd6b69bb4914c0eb)), refs [#1558](https://github.com/noahdgrant/nightshift/issues/1558)
* **cli:** integer math that does not fit is handled ([#1580](https://github.com/noahdgrant/nightshift/issues/1580)) ([b01b55b](https://github.com/noahdgrant/nightshift/commit/b01b55baac6d76dd9ccf8bf6ed8dab57363345fb)), refs [#1563](https://github.com/noahdgrant/nightshift/issues/1563)
* **cli:** no error is dropped without a reason ([#1579](https://github.com/noahdgrant/nightshift/issues/1579)) ([93e3b53](https://github.com/noahdgrant/nightshift/commit/93e3b53c431b08357cc68600d106b1976fa4a5ed)), refs [#1564](https://github.com/noahdgrant/nightshift/issues/1564)
* **cli:** ns merges no unit whose merge the deploy page guards ([#1594](https://github.com/noahdgrant/nightshift/issues/1594)) ([1e67342](https://github.com/noahdgrant/nightshift/commit/1e67342aa11d8bf03d18c40b2465335d06800a2c)), refs [#1588](https://github.com/noahdgrant/nightshift/issues/1588)
* **cli:** six tests pass on a busy machine ([#1599](https://github.com/noahdgrant/nightshift/issues/1599)) ([491361e](https://github.com/noahdgrant/nightshift/commit/491361e3ed7dba241d3c9554ae2d62844f0ade59)), refs [#1590](https://github.com/noahdgrant/nightshift/issues/1590)
* **cli:** the Rust language pack leaves off two lints whose fix it forbids ([#1596](https://github.com/noahdgrant/nightshift/issues/1596)) ([8e51d0c](https://github.com/noahdgrant/nightshift/commit/8e51d0c39a88e015873d56a348a4a9ecbcb300a6)), refs [#1595](https://github.com/noahdgrant/nightshift/issues/1595)


### Refactoring

* **cli:** every match names its cases ([#1576](https://github.com/noahdgrant/nightshift/issues/1576)) ([661ff46](https://github.com/noahdgrant/nightshift/commit/661ff46c0b5c725c77d22a251bb29b2e6bfaf2fe)), refs [#1565](https://github.com/noahdgrant/nightshift/issues/1565)
* **cli:** float_cmp is on, and only tests compare decimal numbers exactly ([#1592](https://github.com/noahdgrant/nightshift/issues/1592)) ([016f4b1](https://github.com/noahdgrant/nightshift/commit/016f4b1c595c9c277237a45bb8c4f0c8887f5852)), refs [#1589](https://github.com/noahdgrant/nightshift/issues/1589)
* **cli:** ns builds the JSON it prints and logs from types ([#1577](https://github.com/noahdgrant/nightshift/issues/1577)) ([45302b6](https://github.com/noahdgrant/nightshift/commit/45302b6253ff4b1702f0db3dd6bb33bd2d3071da)), refs [#1570](https://github.com/noahdgrant/nightshift/issues/1570)
* **cli:** ns reads its own records and events into types ([#1575](https://github.com/noahdgrant/nightshift/issues/1575)) ([df9b9ad](https://github.com/noahdgrant/nightshift/commit/df9b9ad81f53610b64107b7e3b12ff552fcb4707)), refs [#1561](https://github.com/noahdgrant/nightshift/issues/1561)
* **cli:** the code passes the rest of clippy's pedantic lints ([#1581](https://github.com/noahdgrant/nightshift/issues/1581)) ([e2d0e16](https://github.com/noahdgrant/nightshift/commit/e2d0e1662379a66cc201a7a035ab8064b594c7ad)), refs [#1566](https://github.com/noahdgrant/nightshift/issues/1566)
* **cli:** what Claude Code writes is read into types ([#1569](https://github.com/noahdgrant/nightshift/issues/1569)) ([b3cba06](https://github.com/noahdgrant/nightshift/commit/b3cba06f4397e41bc49b457e6100b533908b4ee1)), refs [#1560](https://github.com/noahdgrant/nightshift/issues/1560)
* **cli:** what GitHub answers is read into types ([#1574](https://github.com/noahdgrant/nightshift/issues/1574)) ([3f7e9d5](https://github.com/noahdgrant/nightshift/commit/3f7e9d587f27ffa82f0b0a3585a9b56c90a1d17f)), refs [#1559](https://github.com/noahdgrant/nightshift/issues/1559)

## [0.23.1](https://github.com/noahdgrant/nightshift/compare/v0.23.0...v0.23.1) (2026-12-29)


### Bug Fixes

* **repo:** a release builds its binary when a test runs ns in the repository ([#1522](https://github.com/noahdgrant/nightshift/issues/1522)) ([9f5b95a](https://github.com/noahdgrant/nightshift/commit/9f5b95abb161cc2c71a203985e554fb9004fd573)), refs [#1521](https://github.com/noahdgrant/nightshift/issues/1521)

## [0.23.0](https://github.com/noahdgrant/nightshift/compare/v0.22.0...v0.23.0) (2026-12-29)


### Features

* **cli:** ns eval run runs a project's own evals ([#1517](https://github.com/noahdgrant/nightshift/issues/1517)) ([f8d9695](https://github.com/noahdgrant/nightshift/commit/f8d96952a05b01effbdbdf3047ea8aa8798d037a)), refs [#1516](https://github.com/noahdgrant/nightshift/issues/1516)
* **skills:** ns-design-eval helps a project create evals ([#1519](https://github.com/noahdgrant/nightshift/issues/1519)) ([8f5450d](https://github.com/noahdgrant/nightshift/commit/8f5450d02e6489a1cb2c382034fcdcddb181d729)), refs [#1515](https://github.com/noahdgrant/nightshift/issues/1515)


### Bug Fixes

* **cli:** an approval of a merge counts in a repository with the framework alone ([#1513](https://github.com/noahdgrant/nightshift/issues/1513)) ([6155ae4](https://github.com/noahdgrant/nightshift/commit/6155ae48ef2fcec78519b2e5410a22f87090dc14)), refs [#1512](https://github.com/noahdgrant/nightshift/issues/1512)


### Documentation

* **skills:** ns-sdlc-ship says how the owner approves a merge from the chat ([#1511](https://github.com/noahdgrant/nightshift/issues/1511)) ([12e17f8](https://github.com/noahdgrant/nightshift/commit/12e17f8529d0f4317cf42560a8a07c8661bab432)), refs [#1510](https://github.com/noahdgrant/nightshift/issues/1510)

## [0.22.0](https://github.com/noahdgrant/nightshift/compare/v0.21.0...v0.22.0) (2026-12-28)


### Features

* **cli:** a person approves a merge from the chat ([#1508](https://github.com/noahdgrant/nightshift/issues/1508)) ([683bf7d](https://github.com/noahdgrant/nightshift/commit/683bf7d8acf2cd9b1ed48d947fb9f93849a6fe14)), refs [#1507](https://github.com/noahdgrant/nightshift/issues/1507)


### Bug Fixes

* **cli:** an approved merge by a tool says that it lacks the repository ([#1506](https://github.com/noahdgrant/nightshift/issues/1506)) ([e9b8c7b](https://github.com/noahdgrant/nightshift/commit/e9b8c7b8f46a8ca57cee04cb50e56cef814bc364)), refs [#1504](https://github.com/noahdgrant/nightshift/issues/1504)


### Documentation

* **repo:** a deploy page guards the merge of a release ([#1503](https://github.com/noahdgrant/nightshift/issues/1503)) ([d81df4d](https://github.com/noahdgrant/nightshift/commit/d81df4d9b11ff5ae5d3a193431356ed68e9ad94b)), refs [#1501](https://github.com/noahdgrant/nightshift/issues/1501)

## [0.21.0](https://github.com/noahdgrant/nightshift/compare/v0.20.1...v0.21.0) (2026-12-28)


### ⚠ BREAKING CHANGES

* **cli:** the state `verify`, its move reason `verify_full`, the skill `ns-sdlc-verify`, `ns eval run verify` and the keys `[model] verify` and `[effort] verify` are gone. A move out of `review` has a new field, `requirements`. In `ns unit show`, `artifacts.verify` and `findings.verification` are `proof`. A unit left in `verify` starts over from its build.
* **skills:** there is no ns-tdd skill. Use ns-sdlc-build, which also starts for work done test-first and for writing tests alone.
* **skills:** ns-api-design, ns-architecture-design, ns-ci-design, ns-cli-design, ns-permission-design and ns-service-design are now ns-design-api, ns-design-architecture, ns-design-ci, ns-design-cli, ns-design-permission and ns-design-service. No old name is kept.

### Features

* **cli:** a session cannot merge while a check is unfinished or failed ([#1459](https://github.com/noahdgrant/nightshift/issues/1459)) ([520a0ec](https://github.com/noahdgrant/nightshift/commit/520a0ec30490fcbb3f7ee1d03de98506807cf43d)), refs [#1457](https://github.com/noahdgrant/nightshift/issues/1457)
* **cli:** an approval given beforehand covers a change request ns did not make ([#1477](https://github.com/noahdgrant/nightshift/issues/1477)) ([890abcd](https://github.com/noahdgrant/nightshift/commit/890abcde220cd4bcde4e2a7dd1f36d6cc240d38c)), refs [#1474](https://github.com/noahdgrant/nightshift/issues/1474)
* **cli:** the review proves the requirements, and verify is gone ([#1463](https://github.com/noahdgrant/nightshift/issues/1463)) ([82aa338](https://github.com/noahdgrant/nightshift/commit/82aa33810836b062e167934e4eecac6ad4bac18c)), refs [#1445](https://github.com/noahdgrant/nightshift/issues/1445)
* **skills:** ns-design-documentation, and a review that cuts needless docs and comments ([#1458](https://github.com/noahdgrant/nightshift/issues/1458)) ([458f386](https://github.com/noahdgrant/nightshift/commit/458f386c8dab07eaeb736e2313820303da2af442)), refs [#1451](https://github.com/noahdgrant/nightshift/issues/1451)
* **skills:** ns-sdlc-ship takes a commit to a merged change request ([#1450](https://github.com/noahdgrant/nightshift/issues/1450)) ([d1fe4c8](https://github.com/noahdgrant/nightshift/commit/d1fe4c82c2905e840f19a909b1dbf0ffcb514b15)), refs [#1443](https://github.com/noahdgrant/nightshift/issues/1443)
* **skills:** ns-triage says what the next step for an issue is ([#1470](https://github.com/noahdgrant/nightshift/issues/1470)) ([0b86017](https://github.com/noahdgrant/nightshift/commit/0b8601749729cfe803301608c90ad0f8fdacc870)), refs [#1446](https://github.com/noahdgrant/nightshift/issues/1446)
* **skills:** ns-verify-review checks the findings of a review ([#1456](https://github.com/noahdgrant/nightshift/issues/1456)) ([e7de0ca](https://github.com/noahdgrant/nightshift/commit/e7de0cad6a6c348593fc10e6446e34fe6ccc0188)), refs [#1444](https://github.com/noahdgrant/nightshift/issues/1444)


### Bug Fixes

* **cli:** a merge by a tool is held to the deploy page ([#1484](https://github.com/noahdgrant/nightshift/issues/1484)) ([f7e252b](https://github.com/noahdgrant/nightshift/commit/f7e252b19540d984d6d772ee2412e29a9a4ea997)), refs [#1481](https://github.com/noahdgrant/nightshift/issues/1481)
* **cli:** a proof is read for every requirement a heading names ([#1465](https://github.com/noahdgrant/nightshift/issues/1465)) ([fd2c184](https://github.com/noahdgrant/nightshift/commit/fd2c184472a9763c0433d7b1c67e7e9b45512a2e)), refs [#1464](https://github.com/noahdgrant/nightshift/issues/1464)
* **cli:** a session asks before it merges a path with an owner, label or not ([#1473](https://github.com/noahdgrant/nightshift/issues/1473)) ([5bb3707](https://github.com/noahdgrant/nightshift/commit/5bb370780e22304c30733b23ff4732ae3e08a100)), refs [#1469](https://github.com/noahdgrant/nightshift/issues/1469)
* **cli:** a unit a person repaired, closed or lost says how to go on ([#1478](https://github.com/noahdgrant/nightshift/issues/1478)) ([8ddfe9e](https://github.com/noahdgrant/nightshift/commit/8ddfe9ea35574804748a5881362b2428425d958d)), refs [#1472](https://github.com/noahdgrant/nightshift/issues/1472)
* **cli:** an unattended plan does not copy the markers of ns into a project's work ([#1480](https://github.com/noahdgrant/nightshift/issues/1480)) ([2cef7ad](https://github.com/noahdgrant/nightshift/commit/2cef7add19f17d14b419cc63b5ed6ba876e4a0e4)), refs [#1437](https://github.com/noahdgrant/nightshift/issues/1437)
* **cli:** ns eval runs a plan for a unit as the one reply ns takes ([#1500](https://github.com/noahdgrant/nightshift/issues/1500)) ([f14028a](https://github.com/noahdgrant/nightshift/commit/f14028a703ded582f864b71f04d26db635c81591)), refs [#1493](https://github.com/noahdgrant/nightshift/issues/1493)
* **cli:** stopping everything works without a night ([#1475](https://github.com/noahdgrant/nightshift/issues/1475)) ([2a53ad4](https://github.com/noahdgrant/nightshift/commit/2a53ad4ce96435e2f9e62137268fdb7cf7320081)), refs [#1467](https://github.com/noahdgrant/nightshift/issues/1467)
* **cli:** the evals of a spec and a plan can run the text an unattended session gets ([#1485](https://github.com/noahdgrant/nightshift/issues/1485)) ([3c87adc](https://github.com/noahdgrant/nightshift/commit/3c87adc14368964f0a8fe8b6c47ce99e7ca54a54)), refs [#1482](https://github.com/noahdgrant/nightshift/issues/1482)
* **cli:** the merge hook lets the usual wait for checks through ([#1461](https://github.com/noahdgrant/nightshift/issues/1461)) ([086a73f](https://github.com/noahdgrant/nightshift/commit/086a73f48eecfea0b65b14df0dd101af4be5c221)), refs [#1460](https://github.com/noahdgrant/nightshift/issues/1460)
* **cli:** triage reads the answer to its question from a comment ([#1479](https://github.com/noahdgrant/nightshift/issues/1479)) ([3182e1b](https://github.com/noahdgrant/nightshift/commit/3182e1b69fdca49a0784af10a3dac0e9c48ff6f3)), refs [#1468](https://github.com/noahdgrant/nightshift/issues/1468)
* **skills:** an unattended plan has no slice that is only tests ([#1491](https://github.com/noahdgrant/nightshift/issues/1491)) ([af5fcb9](https://github.com/noahdgrant/nightshift/commit/af5fcb94f7fd7f5fc39a0b51d9425345f80b054b)), refs [#1483](https://github.com/noahdgrant/nightshift/issues/1483)
* **skills:** maintain leaves finding the cause to ns-troubleshoot ([#1447](https://github.com/noahdgrant/nightshift/issues/1447)) ([8fe9e86](https://github.com/noahdgrant/nightshift/commit/8fe9e864c54741f59ed7fe72090c280cdb6cc124)), refs [#1442](https://github.com/noahdgrant/nightshift/issues/1442)


### Refactoring

* **cli:** commands keep only the comments that say what code cannot ([#1494](https://github.com/noahdgrant/nightshift/issues/1494)) ([25fbd8c](https://github.com/noahdgrant/nightshift/commit/25fbd8c74e0d4ae96d985009ffdeb084c8d58764)), refs [#1488](https://github.com/noahdgrant/nightshift/issues/1488)
* **cli:** forge and harness keep only the comments that say what code cannot ([#1492](https://github.com/noahdgrant/nightshift/issues/1492)) ([4185d44](https://github.com/noahdgrant/nightshift/commit/4185d44e7b4f14660e9628f83a253dfd1624c980)), refs [#1486](https://github.com/noahdgrant/nightshift/issues/1486)
* **cli:** states keep only the comments that say what code cannot ([#1495](https://github.com/noahdgrant/nightshift/issues/1495)) ([3e113be](https://github.com/noahdgrant/nightshift/commit/3e113be831c14a3c566abf3d0698aebb5e3b843c)), refs [#1487](https://github.com/noahdgrant/nightshift/issues/1487)
* **cli:** the first half of the other source keeps only the comments that say what code cannot ([#1498](https://github.com/noahdgrant/nightshift/issues/1498)) ([1555c9e](https://github.com/noahdgrant/nightshift/commit/1555c9e85935ecb83fd6d5b3e9a26bf3b96f4475)), refs [#1489](https://github.com/noahdgrant/nightshift/issues/1489)
* **cli:** the second half of the other source keeps only the comments that say what code cannot ([#1499](https://github.com/noahdgrant/nightshift/issues/1499)) ([7e7acf6](https://github.com/noahdgrant/nightshift/commit/7e7acf66242ac3a2e926ba4fbfe223705bbe577c)), refs [#1496](https://github.com/noahdgrant/nightshift/issues/1496)
* **skills:** the design skills are named ns-design-* ([#1448](https://github.com/noahdgrant/nightshift/issues/1448)) ([e405b2a](https://github.com/noahdgrant/nightshift/commit/e405b2a2534dea1e95772c23d44c126d9348ff5e)), refs [#1440](https://github.com/noahdgrant/nightshift/issues/1440)
* **skills:** the test-driven loop is part of ns-sdlc-build ([#1455](https://github.com/noahdgrant/nightshift/issues/1455)) ([eb70b2e](https://github.com/noahdgrant/nightshift/commit/eb70b2e78a31bf85bef8385b4a7bb9b504c9ef5d)), refs [#1441](https://github.com/noahdgrant/nightshift/issues/1441)


### Documentation

* **repo:** cut the pages in docs to what only they can say ([#1466](https://github.com/noahdgrant/nightshift/issues/1466)) ([97774a3](https://github.com/noahdgrant/nightshift/commit/97774a394442b4dc8d671971919aa06390bc54f8)), refs [#1453](https://github.com/noahdgrant/nightshift/issues/1453)
* **repo:** cut the README to what a new user needs ([#1462](https://github.com/noahdgrant/nightshift/issues/1462)) ([753b1dd](https://github.com/noahdgrant/nightshift/commit/753b1dd2435bf678639fb1681c6510d32a3a7b8c)), refs [#1452](https://github.com/noahdgrant/nightshift/issues/1452)

## [0.20.1](https://github.com/noahdgrant/nightshift/compare/v0.20.0...v0.20.1) (2026-12-27)


### Bug Fixes

* **cli:** a build with nothing to defend can leave a section empty ([#1434](https://github.com/noahdgrant/nightshift/issues/1434)) ([c40a711](https://github.com/noahdgrant/nightshift/commit/c40a71108f18c3a2d3513c48137ecb19ed5de1c4)), refs [#1429](https://github.com/noahdgrant/nightshift/issues/1429)
* **cli:** a move to a new version writes files nobody asked for and hides what it needs ([#1432](https://github.com/noahdgrant/nightshift/issues/1432)) ([c83f468](https://github.com/noahdgrant/nightshift/commit/c83f4687e2acd88704a9a8b7314d1e0d74deb91f)), refs [#1431](https://github.com/noahdgrant/nightshift/issues/1431)
* **skills:** a plan cuts slices of work that is too large for one change ([#1436](https://github.com/noahdgrant/nightshift/issues/1436)) ([ce858f8](https://github.com/noahdgrant/nightshift/commit/ce858f820711509db7c625ac5256e7b5cba47a32)), refs [#1412](https://github.com/noahdgrant/nightshift/issues/1412)

## [0.20.0](https://github.com/noahdgrant/nightshift/compare/v0.19.1...v0.20.0) (2026-12-26)


### ⚠ BREAKING CHANGES

* **skills:** six skills have new names, and the old ones are gone: `ns-idea-to-units` is `ns-sdlc-intent`, `ns-requirements` is `ns-sdlc-spec`, `ns-design-doc` is `ns-sdlc-plan`, `ns-build` is `ns-sdlc-build`, `ns-verify` is `ns-sdlc-verify` and `ns-review` is `ns-sdlc-review`. Change the names in a repository's own pages by hand.

### Features

* **cli:** a change request says how it was tested, its risk and how to revert it ([#1408](https://github.com/noahdgrant/nightshift/issues/1408)) ([17515ce](https://github.com/noahdgrant/nightshift/commit/17515cee8ca7618223bfb66cd202ea149bd1017f)), refs [#1390](https://github.com/noahdgrant/nightshift/issues/1390)
* **cli:** a defect that got past review becomes an eval case ([#1415](https://github.com/noahdgrant/nightshift/issues/1415)) ([40721c3](https://github.com/noahdgrant/nightshift/commit/40721c3c11766b1458c39f60d1fb5a6298c91ad7)), refs [#1392](https://github.com/noahdgrant/nightshift/issues/1392)
* **cli:** a person approves every spec, and the plan of a risky change ([#1377](https://github.com/noahdgrant/nightshift/issues/1377)) ([c39c658](https://github.com/noahdgrant/nightshift/commit/c39c658d7cba87e29a0280fffef00f5076428976)), refs [#1349](https://github.com/noahdgrant/nightshift/issues/1349)
* **cli:** a repository can ask for two people on its riskiest changes ([#1417](https://github.com/noahdgrant/nightshift/issues/1417)) ([ae95399](https://github.com/noahdgrant/nightshift/commit/ae95399b801d42066aaa9c7b5a04cbeda05ad597)), refs [#1393](https://github.com/noahdgrant/nightshift/issues/1393)
* **cli:** a scheduled scan of the code files what it finds ([#1378](https://github.com/noahdgrant/nightshift/issues/1378)) ([48b1ab2](https://github.com/noahdgrant/nightshift/commit/48b1ab2cd4b669385b96909bb2ea380f7ae0c24b)), refs [#1355](https://github.com/noahdgrant/nightshift/issues/1355)
* **cli:** a signal from a running project files an intent ([#1371](https://github.com/noahdgrant/nightshift/issues/1371)) ([0943b69](https://github.com/noahdgrant/nightshift/commit/0943b69236408270c354c565ef4296e5cb7f7585)), refs [#1354](https://github.com/noahdgrant/nightshift/issues/1354)
* **cli:** each review finding is kept with what came of it ([#1406](https://github.com/noahdgrant/nightshift/issues/1406)) ([56d39f6](https://github.com/noahdgrant/nightshift/commit/56d39f61912885c5cdc6d6cda4acfd2cff3f0124)), refs [#1391](https://github.com/noahdgrant/nightshift/issues/1391)
* **cli:** one number for each stage says where the work is weak ([#1396](https://github.com/noahdgrant/nightshift/issues/1396)) ([a88af3b](https://github.com/noahdgrant/nightshift/commit/a88af3b8c8674328f0f4c998f522fd6d0b83f793)), refs [#1351](https://github.com/noahdgrant/nightshift/issues/1351)
* **cli:** the framework holds a session to the checks, not only asks ([#1360](https://github.com/noahdgrant/nightshift/issues/1360)) ([d06f790](https://github.com/noahdgrant/nightshift/commit/d06f790d47cd63afd228daf858f99b0b2c77558b)), refs [#1341](https://github.com/noahdgrant/nightshift/issues/1341)
* **cli:** the spec and the plan are comments on the issue ([#1369](https://github.com/noahdgrant/nightshift/issues/1369)) ([fc2b562](https://github.com/noahdgrant/nightshift/commit/fc2b56283c0a23cb84bf45a13914cd6923c67d3e)), refs [#1348](https://github.com/noahdgrant/nightshift/issues/1348)
* **skills:** an intent has a template for a feature and one for a bug ([#1366](https://github.com/noahdgrant/nightshift/issues/1366)) ([7db9e59](https://github.com/noahdgrant/nightshift/commit/7db9e5971a052c6f0f77718ca81cccf4670dea95)), refs [#1347](https://github.com/noahdgrant/nightshift/issues/1347)
* **skills:** each stage has one skill, named ns-sdlc-* ([#1356](https://github.com/noahdgrant/nightshift/issues/1356)) ([9cd3cc0](https://github.com/noahdgrant/nightshift/commit/9cd3cc04758fb756c7a8afb49784ea038675098d)), refs [#1346](https://github.com/noahdgrant/nightshift/issues/1346)
* **skills:** ns-sdlc-release prepares a release and stops for a person ([#1365](https://github.com/noahdgrant/nightshift/issues/1365)) ([3a8a111](https://github.com/noahdgrant/nightshift/commit/3a8a111327e2c850cb65cab5bb85f0561e1b0f69)), refs [#1353](https://github.com/noahdgrant/nightshift/issues/1353)
* **skills:** setup asks for a project's policies, and the stages read them ([#1364](https://github.com/noahdgrant/nightshift/issues/1364)) ([8999325](https://github.com/noahdgrant/nightshift/commit/8999325df3ec5fa9683bc8266f8e2327df41889d)), refs [#1350](https://github.com/noahdgrant/nightshift/issues/1350)


### Bug Fixes

* **cli:** a change request from a fork with a unit's branch name hides the unit's own ([#1421](https://github.com/noahdgrant/nightshift/issues/1421)) ([2d81527](https://github.com/noahdgrant/nightshift/commit/2d81527d00f0e3641362e5d643a977f9a87e9fbb)), refs [#1418](https://github.com/noahdgrant/nightshift/issues/1418)
* **cli:** a merge in a loop or with grouped flags gets past the hook ([#1428](https://github.com/noahdgrant/nightshift/issues/1428)) ([601b1fa](https://github.com/noahdgrant/nightshift/commit/601b1fa9fd4236281cb12e02bf314a661f9c1614)), refs [#1426](https://github.com/noahdgrant/nightshift/issues/1426)
* **cli:** a pin is skipped without a word when git refuses the checkout ([#1403](https://github.com/noahdgrant/nightshift/issues/1403)) ([e107048](https://github.com/noahdgrant/nightshift/commit/e10704820abd7e93e7b8d3e3be24238936c5e61c)), refs [#1342](https://github.com/noahdgrant/nightshift/issues/1342)
* **cli:** a plan can name an owned file in a form that is not seen ([#1405](https://github.com/noahdgrant/nightshift/issues/1405)) ([d75eefb](https://github.com/noahdgrant/nightshift/commit/d75eefbec495692a022c57fd0b4c65decb1a838c)), refs [#1387](https://github.com/noahdgrant/nightshift/issues/1387)
* **cli:** a quote in a here-document can hide a guarded command from the hook ([#1401](https://github.com/noahdgrant/nightshift/issues/1401)) ([84aafa3](https://github.com/noahdgrant/nightshift/commit/84aafa3bca96889e3258f44e6dfa1a51b0468f95)), refs [#1368](https://github.com/noahdgrant/nightshift/issues/1368)
* **cli:** a repository's own check for a convention counts, whatever its name ([#1395](https://github.com/noahdgrant/nightshift/issues/1395)) ([9673910](https://github.com/noahdgrant/nightshift/commit/9673910dae2bd8b708bc4b15ae96d28200fb3306)), refs [#1357](https://github.com/noahdgrant/nightshift/issues/1357)
* **cli:** a review can pass with a new finding that has no Fix level line ([#1420](https://github.com/noahdgrant/nightshift/issues/1420)) ([b264650](https://github.com/noahdgrant/nightshift/commit/b2646508e7d6ebc15ec0548e98efaec734d6fdb8)), refs [#1416](https://github.com/noahdgrant/nightshift/issues/1416)
* **cli:** a review can pass with an earlier finding still open ([#1414](https://github.com/noahdgrant/nightshift/issues/1414)) ([e4961de](https://github.com/noahdgrant/nightshift/commit/e4961de6de9d1d5b02d9a3ca38048c079fc04c4b)), refs [#1407](https://github.com/noahdgrant/nightshift/issues/1407)
* **cli:** a session of an eval case can read outside its case ([#1388](https://github.com/noahdgrant/nightshift/issues/1388)) ([8320f8b](https://github.com/noahdgrant/nightshift/commit/8320f8b7f79f4764fd29f99dc5d9af26cb3d40b7)), refs [#1380](https://github.com/noahdgrant/nightshift/issues/1380)
* **cli:** a sync in a worktree's git hook takes a committed skill for an uncommitted one ([#1400](https://github.com/noahdgrant/nightshift/issues/1400)) ([c11caab](https://github.com/noahdgrant/nightshift/commit/c11caabb09f54cbff3b9ee0dd2c2fdea97baf77a)), refs [#1361](https://github.com/noahdgrant/nightshift/issues/1361)
* **cli:** a taken-over unit stuck in verify after a rebase can be resumed ([#1410](https://github.com/noahdgrant/nightshift/issues/1410)) ([e3b6978](https://github.com/noahdgrant/nightshift/commit/e3b69787a74a5383fa1ee67b1088541e80282ac5)), refs [#1319](https://github.com/noahdgrant/nightshift/issues/1319)
* **cli:** a unit's merge approval covers a fork's change request of the same branch name ([#1423](https://github.com/noahdgrant/nightshift/issues/1423)) ([3092213](https://github.com/noahdgrant/nightshift/commit/3092213bc0e00d575d7e777df333b44c78fd0867)), refs [#1422](https://github.com/noahdgrant/nightshift/issues/1422)
* **cli:** a unit's merge approval covers commands that merge something else ([#1425](https://github.com/noahdgrant/nightshift/issues/1425)) ([0a31039](https://github.com/noahdgrant/nightshift/commit/0a3103939f6f2993e9dbd1798fba1edc0547697c)), refs [#1424](https://github.com/noahdgrant/nightshift/issues/1424)
* **cli:** a withheld security finding is shown to sessions whose text may be filed ([#1384](https://github.com/noahdgrant/nightshift/issues/1384)) ([4614108](https://github.com/noahdgrant/nightshift/commit/4614108f37a3641b90d98d0f1acffe2627fffea8)), refs [#1383](https://github.com/noahdgrant/nightshift/issues/1383)
* **cli:** AGENTS.md says to wait for the owner's approval of an owned file ([#1372](https://github.com/noahdgrant/nightshift/issues/1372)) ([bcb2bbb](https://github.com/noahdgrant/nightshift/commit/bcb2bbb9e5bc296271a32b2d45fc71aa46dddc91)), refs [#1363](https://github.com/noahdgrant/nightshift/issues/1363)
* **cli:** ns check in a linked worktree reads the main checkout's rubric files ([#1399](https://github.com/noahdgrant/nightshift/issues/1399)) ([6c7e641](https://github.com/noahdgrant/nightshift/commit/6c7e64155723c1a28561bd91e178ba80f751553f)), refs [#1343](https://github.com/noahdgrant/nightshift/issues/1343)
* **cli:** ns grade improve files a session's text without cleaning it ([#1386](https://github.com/noahdgrant/nightshift/issues/1386)) ([ec1c824](https://github.com/noahdgrant/nightshift/commit/ec1c82476b8c5e00a4233611f5b30ac7136fc9c6)), refs [#1382](https://github.com/noahdgrant/nightshift/issues/1382)
* **cli:** ship can overwrite a commit a person pushed while a unit ran ([#1413](https://github.com/noahdgrant/nightshift/issues/1413)) ([e15ccc3](https://github.com/noahdgrant/nightshift/commit/e15ccc3316f98f8e02f8f436c9d36fcf04893b7d)), refs [#1411](https://github.com/noahdgrant/nightshift/issues/1411)
* **cli:** the hook holds a session in a few cases where it changed nothing ([#1370](https://github.com/noahdgrant/nightshift/issues/1370)) ([4914302](https://github.com/noahdgrant/nightshift/commit/49143029ea3a459e97ca4e555a6d716f22cd8856)), refs [#1367](https://github.com/noahdgrant/nightshift/issues/1367)
* **cli:** the hook misses work in a new nested repository ([#1402](https://github.com/noahdgrant/nightshift/issues/1402)) ([b069bdb](https://github.com/noahdgrant/nightshift/commit/b069bdb4126339bc6a09629fc2f0c6548c17a565)), refs [#1373](https://github.com/noahdgrant/nightshift/issues/1373)
* **cli:** two tests of two_approvals pass with a stale section ([#1427](https://github.com/noahdgrant/nightshift/issues/1427)) ([cd55fb6](https://github.com/noahdgrant/nightshift/commit/cd55fb6c17e405b438bab2df17183089c8c58ff3)), refs [#1419](https://github.com/noahdgrant/nightshift/issues/1419)
* **skills:** a spec stops at contradicting policies, and an intent asks what went wrong ([#1398](https://github.com/noahdgrant/nightshift/issues/1398)) ([8ebb71e](https://github.com/noahdgrant/nightshift/commit/8ebb71e1d6e2c7154a7e86c1abe3c58fe6745903)), refs [#1381](https://github.com/noahdgrant/nightshift/issues/1381)


### Documentation

* **skills:** ns-setup covers hardware in use and rules already there ([#1397](https://github.com/noahdgrant/nightshift/issues/1397)) ([7273ad8](https://github.com/noahdgrant/nightshift/commit/7273ad818e436c9312556df62b3b98a0c7f9e563)), refs [#1358](https://github.com/noahdgrant/nightshift/issues/1358) [#1359](https://github.com/noahdgrant/nightshift/issues/1359)

## [0.19.1](https://github.com/noahdgrant/nightshift/compare/v0.19.0...v0.19.1) (2026-12-25)


### Bug Fixes

* **cli:** a push that a hook stops does not say why ([#1336](https://github.com/noahdgrant/nightshift/issues/1336)) ([8252428](https://github.com/noahdgrant/nightshift/commit/8252428318a36503aaf7d4a7d5bce90251fb99f1)), refs [#1332](https://github.com/noahdgrant/nightshift/issues/1332)
* **cli:** ns check passes without running anything in a subdirectory ([#1340](https://github.com/noahdgrant/nightshift/issues/1340)) ([65601ba](https://github.com/noahdgrant/nightshift/commit/65601badfd2f5a32d8679e89c702bd51958219c9)), refs [#1339](https://github.com/noahdgrant/nightshift/issues/1339)
* **cli:** ns doctor in a worktree checks the main checkout ([#1338](https://github.com/noahdgrant/nightshift/issues/1338)) ([5a56a9f](https://github.com/noahdgrant/nightshift/commit/5a56a9f2d4331e06643ebde6986daafc88f056c9)), refs [#1337](https://github.com/noahdgrant/nightshift/issues/1337)
* **cli:** ns init adds no second line for a label AGENTS.md already has ([#1335](https://github.com/noahdgrant/nightshift/issues/1335)) ([d3f1f04](https://github.com/noahdgrant/nightshift/commit/d3f1f04ccea2824e0e4ef610db3061d5c87134e8)), refs [#1330](https://github.com/noahdgrant/nightshift/issues/1330)
* **repo:** the pre-push hook passes when ns pushes ([#1333](https://github.com/noahdgrant/nightshift/issues/1333)) ([b380270](https://github.com/noahdgrant/nightshift/commit/b3802700f1b6cb56d684131d53e491b7c44dfea1)), refs [#1331](https://github.com/noahdgrant/nightshift/issues/1331)

## [0.19.0](https://github.com/noahdgrant/nightshift/compare/v0.18.0...v0.19.0) (2026-12-25)


### ⚠ BREAKING CHANGES

* **cli:** `[merge] human_review` in `.nightshift/nightshift.toml` is an error. Give its paths an owner in `.github/CODEOWNERS` on the base branch and delete the key. Patterns differ there: `*` stops at a `/`, and `{a,b}` is no choice. The human-review markers in files are no longer read.
* **cli:** `ns repository init` is gone. Run `ns init --factory` for what it did, or `ns init` for the framework alone. A repository set up before this names its layer by running `ns init --factory`; until then the `layer` check of `ns doctor` fails. Commands that work on units stop in a repository that was never set up with the factory.

### Features

* **cli:** [effort] sets the effort of each state's sessions ([#1313](https://github.com/noahdgrant/nightshift/issues/1313)) ([e09d55d](https://github.com/noahdgrant/nightshift/commit/e09d55db17487b6977e64c04303578d799a42d6e)), refs [#1275](https://github.com/noahdgrant/nightshift/issues/1275)
* **cli:** a risk classifier can hold a change for a person ([#1312](https://github.com/noahdgrant/nightshift/issues/1312)) ([6a07bee](https://github.com/noahdgrant/nightshift/commit/6a07beeeb840b4c0617d93e19cb89ff9d3b89af0)), refs [#1273](https://github.com/noahdgrant/nightshift/issues/1273)
* **cli:** checks for the commit title, its closing line and one commit ([#1309](https://github.com/noahdgrant/nightshift/issues/1309)) ([98a2ca5](https://github.com/noahdgrant/nightshift/commit/98a2ca500a8d85c4270d31eef2c04f357c29b69f)), refs [#1266](https://github.com/noahdgrant/nightshift/issues/1266)
* **cli:** CODEOWNERS replaces [merge] human_review ([#1307](https://github.com/noahdgrant/nightshift/issues/1307)) ([c1e9324](https://github.com/noahdgrant/nightshift/commit/c1e93249ae609b9776f59cf6d6e54943a435b280)), refs [#1268](https://github.com/noahdgrant/nightshift/issues/1268)
* **cli:** ns does not run two units that share an area label at once ([#1253](https://github.com/noahdgrant/nightshift/issues/1253)) ([a1ccf9b](https://github.com/noahdgrant/nightshift/commit/a1ccf9bc7894c5e7014e589d159be90f399d2e89))
* **cli:** ns eval run compares a skill with an earlier version ([#1297](https://github.com/noahdgrant/nightshift/issues/1297)) ([a1b14bd](https://github.com/noahdgrant/nightshift/commit/a1b14bdb9406ac490cc0316d7015dc86b6eeab4c)), refs [#1276](https://github.com/noahdgrant/nightshift/issues/1276)
* **cli:** ns grade list shows review rounds by week ([#1292](https://github.com/noahdgrant/nightshift/issues/1292)) ([87c0eba](https://github.com/noahdgrant/nightshift/commit/87c0eba9ed423a568ee34066e89697920617e6d1)), refs [#1280](https://github.com/noahdgrant/nightshift/issues/1280)
* **cli:** ns init sets up the framework, and --factory adds the factory ([#1289](https://github.com/noahdgrant/nightshift/issues/1289)) ([c355dd3](https://github.com/noahdgrant/nightshift/commit/c355dd3b8b5e36534c6469d5d404bf2393927b15)), refs [#1264](https://github.com/noahdgrant/nightshift/issues/1264)
* **cli:** rebase a unit with uncommitted work, and before each verify and review ([#1254](https://github.com/noahdgrant/nightshift/issues/1254)) ([e4390df](https://github.com/noahdgrant/nightshift/commit/e4390dffbdb090627bd0ad5bcd9ef1d44adcf89c))
* **cli:** REVIEW.md replaces docs/agents/review.md ([#1298](https://github.com/noahdgrant/nightshift/issues/1298)) ([6afdb50](https://github.com/noahdgrant/nightshift/commit/6afdb50c75fe29fb4e8ba21daa4c7191c42b5306)), refs [#1267](https://github.com/noahdgrant/nightshift/issues/1267)
* **cli:** setup writes a deploy page for a project that deploys ([#1314](https://github.com/noahdgrant/nightshift/issues/1314)) ([de7fc96](https://github.com/noahdgrant/nightshift/commit/de7fc9645ac53419d9e0c70866858e4b7b7a3fbd)), refs [#1284](https://github.com/noahdgrant/nightshift/issues/1284)
* **cli:** setup writes the chosen conventions into files the repository owns ([#1301](https://github.com/noahdgrant/nightshift/issues/1301)) ([c5dcfa9](https://github.com/noahdgrant/nightshift/commit/c5dcfa914dbd055fd7b4f3cb59df5c429d67c330)), refs [#1265](https://github.com/noahdgrant/nightshift/issues/1265)
* **cli:** several units run at once in a repository, up to [run] max_running ([#1252](https://github.com/noahdgrant/nightshift/issues/1252)) ([8df98f9](https://github.com/noahdgrant/nightshift/commit/8df98f9ee274bc27ba988719659123577b009437))
* **cli:** the review eval runs the verifiers and scores the defect found ([#1305](https://github.com/noahdgrant/nightshift/issues/1305)) ([ad1d950](https://github.com/noahdgrant/nightshift/commit/ad1d950e556eebc29286ae93c788a43b9014bc5d)), refs [#1277](https://github.com/noahdgrant/nightshift/issues/1277)
* **cli:** trace an escaped defect to the change that introduced it ([#1310](https://github.com/noahdgrant/nightshift/issues/1310)) ([8f9c6b4](https://github.com/noahdgrant/nightshift/commit/8f9c6b490ad6318d96b83bf3f115d8afd971c053)), refs [#1279](https://github.com/noahdgrant/nightshift/issues/1279)
* **skills:** ns-setup sets a repository up and proves it ([#1315](https://github.com/noahdgrant/nightshift/issues/1315)) ([3a3723b](https://github.com/noahdgrant/nightshift/commit/3a3723b55d6c061da87f086a31d03925c9e3c0f3)), refs [#1270](https://github.com/noahdgrant/nightshift/issues/1270)
* **skills:** scan for secrets and vulnerable dependencies ([#1290](https://github.com/noahdgrant/nightshift/issues/1290)) ([e4771a4](https://github.com/noahdgrant/nightshift/commit/e4771a4a5948cec650b6ddf968c3e7c6e2edc997)), refs [#1282](https://github.com/noahdgrant/nightshift/issues/1282)
* **skills:** the skills work without a unit ([#1302](https://github.com/noahdgrant/nightshift/issues/1302)) ([89e1ba8](https://github.com/noahdgrant/nightshift/commit/89e1ba85bf3461ac3cdf8d8c4d3a586c0deaa571)), refs [#1269](https://github.com/noahdgrant/nightshift/issues/1269)
* **skills:** turn an idea into linked issues ([#1304](https://github.com/noahdgrant/nightshift/issues/1304)) ([c4563ea](https://github.com/noahdgrant/nightshift/commit/c4563eae07c1b6206e9d3f858e09c0db5fff4e1e)), refs [#1281](https://github.com/noahdgrant/nightshift/issues/1281)


### Bug Fixes

* **cli:** a finding's label is read with its colon outside the bold ([#1326](https://github.com/noahdgrant/nightshift/issues/1326)) ([ec97dea](https://github.com/noahdgrant/nightshift/commit/ec97dea4b638b56bf25498451569ea90e7893781)), refs [#1325](https://github.com/noahdgrant/nightshift/issues/1325)
* **cli:** a replay case starts from the commit before the unit's work, not after its merge ([#1287](https://github.com/noahdgrant/nightshift/issues/1287)) ([4420f3f](https://github.com/noahdgrant/nightshift/commit/4420f3f0268a9574bbc3a86c5114f64d4b4afa4b)), refs [#1260](https://github.com/noahdgrant/nightshift/issues/1260)
* **cli:** a session cannot choose the base its unit is reviewed against ([#1295](https://github.com/noahdgrant/nightshift/issues/1295)) ([541ad86](https://github.com/noahdgrant/nightshift/commit/541ad8600c97e94b903bb9b21d12f06b053daf55)), refs [#1288](https://github.com/noahdgrant/nightshift/issues/1288)
* **cli:** ns doctor catches claude -p running in bare mode ([#1311](https://github.com/noahdgrant/nightshift/issues/1311)) ([2310a7e](https://github.com/noahdgrant/nightshift/commit/2310a7e9ef602102b576f78b669203f028f8caca)), refs [#1262](https://github.com/noahdgrant/nightshift/issues/1262)
* **cli:** ns merges only the commit the review passed ([#1316](https://github.com/noahdgrant/nightshift/issues/1316)) ([03fb871](https://github.com/noahdgrant/nightshift/commit/03fb871165db682c8c04a2c39dae054399abc9f2)), refs [#1306](https://github.com/noahdgrant/nightshift/issues/1306)
* **cli:** ns unit stop is not lost when a waiting unit takes its place ([#1257](https://github.com/noahdgrant/nightshift/issues/1257)) ([afc7bcb](https://github.com/noahdgrant/nightshift/commit/afc7bcbfc7170551a5edc99f87179d3a224a42b4))
* **cli:** unattended writing sessions run contained, not with bypassPermissions on the host ([#1291](https://github.com/noahdgrant/nightshift/issues/1291)) ([e91f3cf](https://github.com/noahdgrant/nightshift/commit/e91f3cf9ce131afc2cfaf973c0e17f99386130d5)), refs [#1258](https://github.com/noahdgrant/nightshift/issues/1258)
* **cli:** units that start together do not lose lines of the shared exclude file ([#1299](https://github.com/noahdgrant/nightshift/issues/1299)) ([b0a06c2](https://github.com/noahdgrant/nightshift/commit/b0a06c2eb9b78f5fafcba5e764ccf43c02b5358a)), refs [#1296](https://github.com/noahdgrant/nightshift/issues/1296)
* **repo:** a unit cannot loosen its own checks or review and merge unattended ([#1286](https://github.com/noahdgrant/nightshift/issues/1286)) ([a44e946](https://github.com/noahdgrant/nightshift/commit/a44e94680ab8d6d73e63f8ae52315b0a65a1c0dc)), refs [#1259](https://github.com/noahdgrant/nightshift/issues/1259)
* **repo:** fix the small findings the reviews left open ([#1318](https://github.com/noahdgrant/nightshift/issues/1318)) ([ca9e72f](https://github.com/noahdgrant/nightshift/commit/ca9e72f03e6c6c31a95c58ab22c64e45042de56d)), refs [#1317](https://github.com/noahdgrant/nightshift/issues/1317)
* **skills:** skill frontmatter is valid YAML, and a test keeps it so ([#1285](https://github.com/noahdgrant/nightshift/issues/1285)) ([47631d3](https://github.com/noahdgrant/nightshift/commit/47631d37e1490329a5a4864cf6ca1fb08b03e6d5)), refs [#1261](https://github.com/noahdgrant/nightshift/issues/1261)


### Performance

* **cli:** a third verifier runs only when the first two disagree ([#1303](https://github.com/noahdgrant/nightshift/issues/1303)) ([4e90789](https://github.com/noahdgrant/nightshift/commit/4e90789ace93274b5c0368db770d74da0821c634)), refs [#1274](https://github.com/noahdgrant/nightshift/issues/1274)
* **cli:** verify after a review fix proves again only what the fix could affect ([#1308](https://github.com/noahdgrant/nightshift/issues/1308)) ([44921fc](https://github.com/noahdgrant/nightshift/commit/44921fcd25ebf63b3e58162abda8be89cc5465d7)), refs [#1283](https://github.com/noahdgrant/nightshift/issues/1283)


### Refactoring

* **skills:** cut what a current model does not need to be told ([#1323](https://github.com/noahdgrant/nightshift/issues/1323)) ([e23ac9a](https://github.com/noahdgrant/nightshift/commit/e23ac9a7b4690da793453ad7611a90fec4b32d70)), refs [#1278](https://github.com/noahdgrant/nightshift/issues/1278)


### Documentation

* **repo:** labels.md names the areas that replaced area:cli ([#1250](https://github.com/noahdgrant/nightshift/issues/1250)) ([e2554da](https://github.com/noahdgrant/nightshift/commit/e2554da4a7ddf269fd72885d0778e613c0328be3)), refs [#1249](https://github.com/noahdgrant/nightshift/issues/1249)
* **repo:** REVIEW.md says a new use of a risky part is a risk ([#1324](https://github.com/noahdgrant/nightshift/issues/1324)) ([eeb32b5](https://github.com/noahdgrant/nightshift/commit/eeb32b59c73e09a01a6f5213bc3dd5fce16b074e)), refs [#1322](https://github.com/noahdgrant/nightshift/issues/1322)

## [0.18.0](https://github.com/noahdgrant/nightshift/compare/v0.17.0...v0.18.0) (2026-12-13)


### Features

* **cli:** a unit resumed in build, verify or review is rebased onto a base that moved ([#1244](https://github.com/noahdgrant/nightshift/issues/1244)) ([f661ab9](https://github.com/noahdgrant/nightshift/commit/f661ab9cbee58b75675d93f070fdef583a297d3d)), closes [#1235](https://github.com/noahdgrant/nightshift/issues/1235)
* **cli:** a unit sent back by a rebase conflict in ship merges next ([#1245](https://github.com/noahdgrant/nightshift/issues/1245)) ([527446d](https://github.com/noahdgrant/nightshift/commit/527446d1101ef312cb69b4aa4a2dea7dc6415a45)), closes [#1222](https://github.com/noahdgrant/nightshift/issues/1222)
* **cli:** ns runner start works only the units that match a milestone, type or label ([#1243](https://github.com/noahdgrant/nightshift/issues/1243)) ([734ca6d](https://github.com/noahdgrant/nightshift/commit/734ca6db19ed75c0de18cf615f2ad88e7072510c))
* **skills:** an api-design skill ([#1240](https://github.com/noahdgrant/nightshift/issues/1240)) ([2dbf115](https://github.com/noahdgrant/nightshift/commit/2dbf115cb40e21a3a14d1fbdee4975b0be278ece))


### Bug Fixes

* **cli:** a review after a build that rebased the branch reads the unit's change alone ([#1237](https://github.com/noahdgrant/nightshift/issues/1237)) ([189c84e](https://github.com/noahdgrant/nightshift/commit/189c84eb5880b91838bc76f4a5fecf13a4b1ba53))

## [0.17.0](https://github.com/noahdgrant/nightshift/compare/v0.16.0...v0.17.0) (2026-12-11)


### Features

* **cli:** a repository sets environment variables for each unit, naming its workspace ([#1231](https://github.com/noahdgrant/nightshift/issues/1231)) ([51c78ca](https://github.com/noahdgrant/nightshift/commit/51c78caa5cf65f1a5e1ee4dcb990098cb835eaa4))
* **cli:** a unit a person merged during a night is graded and its workspace pruned before the next unit ([#1232](https://github.com/noahdgrant/nightshift/issues/1232)) ([1c150b7](https://github.com/noahdgrant/nightshift/commit/1c150b749b0d24d5cbab8e616b8dfc253362c768))
* **cli:** after a conflict-only build, verify and review only what the resolution changed ([#1230](https://github.com/noahdgrant/nightshift/issues/1230)) ([14bcffe](https://github.com/noahdgrant/nightshift/commit/14bcffe30b5d09729a947557b84a33782ae126ed))
* **cli:** the runner keeps going until --until, and starts units that become ready while it runs ([#1233](https://github.com/noahdgrant/nightshift/issues/1233)) ([76bd6ac](https://github.com/noahdgrant/nightshift/commit/76bd6ac308be160e5b7f77d9ebaf25783cc9d4f4))
* **cli:** verify does not rerun the repository's checks on a commit where they already passed ([#1228](https://github.com/noahdgrant/nightshift/issues/1228)) ([263654c](https://github.com/noahdgrant/nightshift/commit/263654cb85ac5088ce75d82382594308a5d7c3a2))

## [0.16.0](https://github.com/noahdgrant/nightshift/compare/v0.15.0...v0.16.0) (2026-12-09)


### Features

* **cli:** a unit whose description names a blocker in a form ns doesn't read is treated as blocked ([#1220](https://github.com/noahdgrant/nightshift/issues/1220)) ([7f780d1](https://github.com/noahdgrant/nightshift/commit/7f780d123bb44c59c900018259f065f143914391))
* **cli:** after-merge items that depend on a later change request are checked without a running unit ([#1218](https://github.com/noahdgrant/nightshift/issues/1218)) ([8110ce7](https://github.com/noahdgrant/nightshift/commit/8110ce7a86e18e7b835aa4d90b32a4ca90563f8b))
* **cli:** ns unit hold and release keep a ready unit out of the runner ([#1212](https://github.com/noahdgrant/nightshift/issues/1212)) ([88a042f](https://github.com/noahdgrant/nightshift/commit/88a042f53fa20580db14fa0d0ba45fecfb29bed4)), closes [#1211](https://github.com/noahdgrant/nightshift/issues/1211)
* **cli:** ns unit wait reports a unit stopped and a merge that failed ([#1217](https://github.com/noahdgrant/nightshift/issues/1217)) ([104a1bc](https://github.com/noahdgrant/nightshift/commit/104a1bc372606547c0f3621a557b0570fb87833f))


### Bug Fixes

* **cli:** a late reply doesn't replace a session's build summary ([#1204](https://github.com/noahdgrant/nightshift/issues/1204)) ([5578133](https://github.com/noahdgrant/nightshift/commit/55781332bb98ecf172271412b15ceed3f9a2a457))
* **cli:** a unit stuck after a conflict build resumes, though its workspace is ahead of its own change request ([#1213](https://github.com/noahdgrant/nightshift/issues/1213)) ([5f8766f](https://github.com/noahdgrant/nightshift/commit/5f8766f38c4e7a9b67225774ba3cd2177ca14c62))
* **cli:** a unit whose UI the browser tests don't screenshot isn't left inconclusive ([#1216](https://github.com/noahdgrant/nightshift/issues/1216)) ([281794d](https://github.com/noahdgrant/nightshift/commit/281794d34617c35e0209514492c507527025b73a))
* **cli:** the retrospective doesn't hold a unit open waiting for a later change request ([#1215](https://github.com/noahdgrant/nightshift/issues/1215)) ([f12a277](https://github.com/noahdgrant/nightshift/commit/f12a277e2c03430d0c0a67d2c550886eed6bd5dc))
* **cli:** with the merge queue off, ship rebases a change request that conflicts ([#1206](https://github.com/noahdgrant/nightshift/issues/1206)) ([84d1b97](https://github.com/noahdgrant/nightshift/commit/84d1b9796c74614727ac5905e12ec5588161ef3a))

## [0.15.0](https://github.com/noahdgrant/nightshift/compare/v0.14.0...v0.15.0) (2026-12-08)


### Features

* **cli:** a ship conflict names its files and the base commits, and skills tell features to register themselves ([#1189](https://github.com/noahdgrant/nightshift/issues/1189)) ([75b9b87](https://github.com/noahdgrant/nightshift/commit/75b9b87ddaa4dc7e9b1cb8223e47e2be98201248))
* **cli:** done-when items only a merge can prove are checked after the merge ([#1200](https://github.com/noahdgrant/nightshift/issues/1200)) ([f9ac255](https://github.com/noahdgrant/nightshift/commit/f9ac2554178250ce34e7013352ca50f172e0f8d8))
* **cli:** ship can skip re-running checks locally after a rebase and let CI decide ([#1198](https://github.com/noahdgrant/nightshift/issues/1198)) ([579adf6](https://github.com/noahdgrant/nightshift/commit/579adf658eadb662cf3323be8d451f8c09d554fa)), closes [#1195](https://github.com/noahdgrant/nightshift/issues/1195)
* **cli:** UI changes carry screenshots through verify, review and the change request ([#1194](https://github.com/noahdgrant/nightshift/issues/1194)) ([c67bd7d](https://github.com/noahdgrant/nightshift/commit/c67bd7db8258cf8bd4d9444b664ec8864163683f))
* **skills:** a permission-design skill ([#1185](https://github.com/noahdgrant/nightshift/issues/1185)) ([8ee1ef0](https://github.com/noahdgrant/nightshift/commit/8ee1ef0d946454afedc53cf91262e606231c9df2))
* **skills:** an API behind every action, and an ns-moonshot skill ([76843b9](https://github.com/noahdgrant/nightshift/commit/76843b9424cae8e26db4af7fbd5a233dd4886888))
* **skills:** an API behind every action, and an ns-moonshot skill for outsized goals ([#1180](https://github.com/noahdgrant/nightshift/issues/1180)) ([76843b9](https://github.com/noahdgrant/nightshift/commit/76843b9424cae8e26db4af7fbd5a233dd4886888))


### Bug Fixes

* **cli:** a later build is given the earlier build's summary, so a conflict build keeps the unit's whole summary ([#1182](https://github.com/noahdgrant/nightshift/issues/1182)) ([088393f](https://github.com/noahdgrant/nightshift/commit/088393f37f723d5b65178b930cf6b3b36f883a83)), closes [#1177](https://github.com/noahdgrant/nightshift/issues/1177)
* **cli:** a name that holds CHECK, such as IOF_CHECK_SKIP, no longer makes a passing requirement unreadable ([#1190](https://github.com/noahdgrant/nightshift/issues/1190)) ([bb2489e](https://github.com/noahdgrant/nightshift/commit/bb2489e200ef0143abc76b83542bb2a5ec70ddab))
* **cli:** ns runs the full checks after a build and hands failures back to its session ([#1183](https://github.com/noahdgrant/nightshift/issues/1183)) ([d96fe69](https://github.com/noahdgrant/nightshift/commit/d96fe69d41ba416eb0a4410faddabed4e4a17564)), closes [#1178](https://github.com/noahdgrant/nightshift/issues/1178)
* **cli:** ship reads the approvals again once the checks pass, so one given while it waits lets the unit merge ([#1192](https://github.com/noahdgrant/nightshift/issues/1192)) ([7edfc87](https://github.com/noahdgrant/nightshift/commit/7edfc87e3e692e5583a718c208795baf491c51c7)), closes [#1191](https://github.com/noahdgrant/nightshift/issues/1191)


### Documentation

* **skills:** ns-ci-design skips whole jobs, caches from main, runs cases in parallel and bounds package installs ([#1199](https://github.com/noahdgrant/nightshift/issues/1199)) ([0a5275e](https://github.com/noahdgrant/nightshift/commit/0a5275e39fb6afca43ba1e1045b0916373d238d4))

## [0.14.0](https://github.com/noahdgrant/nightshift/compare/v0.13.0...v0.14.0) (2026-12-06)


### Features

* **cli:** a supervised review offers its sessions and verifiers at once ([#1173](https://github.com/noahdgrant/nightshift/issues/1173)) ([bd5a2f2](https://github.com/noahdgrant/nightshift/commit/bd5a2f2767f3b2dd1ac3ac92815eb2b0fd4fcbde))
* **cli:** a supervised session keeps its transcript, and ns-supervise says how to supervise ([#1169](https://github.com/noahdgrant/nightshift/issues/1169)) ([6f24dca](https://github.com/noahdgrant/nightshift/commit/6f24dcaf72ea9f30229ae95fd6d0a3fe232702e2))
* **cli:** a supervised session that goes wrong costs what a headless one does ([#1168](https://github.com/noahdgrant/nightshift/issues/1168)) ([b00a8d6](https://github.com/noahdgrant/nightshift/commit/b00a8d649ea25af5fa6cdf9ef74c1110067d4b78))
* **cli:** let a person approve needs-human-merge merges ahead of time, so the supervisor hook allows them ([#1174](https://github.com/noahdgrant/nightshift/issues/1174)) ([b2d9196](https://github.com/noahdgrant/nightshift/commit/b2d91966b58801e409d042ff84ace06853781f73))
* **cli:** ns runner start --supervised works through the night with a supervisor running the sessions ([#1171](https://github.com/noahdgrant/nightshift/issues/1171)) ([7001774](https://github.com/noahdgrant/nightshift/commit/70017744e9ddd4661ee155e6ffb65def36e3d87e))
* **cli:** ns unit run --supervised runs each session as an offer a supervisor runs ([#1166](https://github.com/noahdgrant/nightshift/issues/1166)) ([f2ad1cd](https://github.com/noahdgrant/nightshift/commit/f2ad1cd3f7115069c9b5fc8512e47482dad3cd89))
* **cli:** ship merges an approved unit itself, so a night with approvals keeps moving ([#1175](https://github.com/noahdgrant/nightshift/issues/1175)) ([1f81a20](https://github.com/noahdgrant/nightshift/commit/1f81a204a547a6552e04e5512ff51afa0a28e9b7))

## [0.13.0](https://github.com/noahdgrant/nightshift/compare/v0.12.0...v0.13.0) (2026-12-06)


### Features

* **cli:** ns event list follows every unit's moves in one stream ([#1153](https://github.com/noahdgrant/nightshift/issues/1153)) ([2881680](https://github.com/noahdgrant/nightshift/commit/2881680f944bc10b8d122fc820ca5ebd49fd91cc))
* **cli:** ns runner stop ends the night in order, and an interrupt does the same ([#1158](https://github.com/noahdgrant/nightshift/issues/1158)) ([3c03d1e](https://github.com/noahdgrant/nightshift/commit/3c03d1e75da643a6448fa29babd778ec7af5bbeb))
* **cli:** ns unit stop ends a running unit at once, and it resumes where it stopped ([#1157](https://github.com/noahdgrant/nightshift/issues/1157)) ([a858eab](https://github.com/noahdgrant/nightshift/commit/a858eab98587d0a5ec6b6dc958c8ff384d1ce231))
* **cli:** ns workspace prune removes the workspaces of merged units ([#1156](https://github.com/noahdgrant/nightshift/issues/1156)) ([aa3336b](https://github.com/noahdgrant/nightshift/commit/aa3336b9da8d768235c4c92bf32dfda28e20c0c2))


### Bug Fixes

* **cli:** a unit waiting for a person to merge is no longer logged as done ([#1151](https://github.com/noahdgrant/nightshift/issues/1151)) ([3c2d19c](https://github.com/noahdgrant/nightshift/commit/3c2d19c1dc00a01698fffc327bf2a5d0c329a775))
* **cli:** no test runs a program another test's child can hold busy ([#1155](https://github.com/noahdgrant/nightshift/issues/1155)) ([08afdfd](https://github.com/noahdgrant/nightshift/commit/08afdfd532fe1f00a7660a48080c7cea021aac25))

## [0.12.0](https://github.com/noahdgrant/nightshift/compare/v0.11.0...v0.12.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* **cli:** every command is renamed, with no alias:
    - ns auto -> ns runner start
    - ns check -> ns workspace check
    - ns config forge <forge> --account <a> -> ns forge set <forge> <a>
    - ns define <unit> -> ns unit define <unit>
    - ns doctor -> ns repository check
    - ns eval review -> ns eval run review
    - ns eval verify -> ns eval run verify
    - ns eval replay --model <m>... -> ns replay run <m>...
    - ns eval add review <commit> --unit <n> --as <case> -> ns eval add <commit> <n> <case>
    - ns eval add replay <unit> --as <case> -> ns replay add <unit> <case>
    - ns eval suggest -> ns eval suggest (unchanged)
    - ns grades -> ns grade list
    - ns hook session-start|pre-tool -> ns hook run session-start|pre-tool
    - ns improve -> ns grade improve
    - ns init -> ns repository init
    - ns log <unit> -> ns unit log <unit>
    - ns plan <unit> -> ns unit plan <unit>
    - ns retro <unit> -> ns unit grade <unit>
    - ns run <unit> -> ns unit run <unit>
    - ns runner install|remove -> unchanged
    - ns self install <v> -> ns release install <v>
    - ns status -> ns unit list
    - ns status --attention [--json] -> ns unit list --attention [--json]
    - ns status <unit> [--findings] -> ns unit show <unit> [--findings]
    - ns sync -> ns repository sync
    - ns triage [unit] -> ns unit triage [unit]
    - ns troubleshoot <unit> -> ns unit troubleshoot <unit>
    - ns upgrade [v] -> ns pin set [v]
    - ns wait -> ns unit wait
    - ns workspace new|remove -> unchanged
    A runner installed before this runs `ns auto`; run `ns runner install`
    again after moving the pin.
* **cli:** `unit` is a number, not a string, on the `ns run` events `state`, `move`, `waiting`, `took_over`, `merged`, `comments_since_stuck`, `decided`, `not_merged`, `rerun`, `session` and `heartbeat`, on the `retrospective` line of `ns retro`, on the line `ns wait` prints, on `ns eval suggest --json`, and on the lines of `ns workspace new` and `ns workspace remove`. `ns workspace` now refuses a unit that is not a number, as `ns run` does.

### Features

* **cli:** every command is ns &lt;noun&gt; &lt;verb&gt; ([#1145](https://github.com/noahdgrant/nightshift/issues/1145)) ([43ac3d8](https://github.com/noahdgrant/nightshift/commit/43ac3d8bc9ee055e5ea591368bf2f32405596b7e))
* **cli:** nightshift.toml holds every setting, with its default and a comment ([#1140](https://github.com/noahdgrant/nightshift/issues/1140)) ([4ff55fa](https://github.com/noahdgrant/nightshift/commit/4ff55fab4650d6b1032e52aeb0a0c46b5dc22338))
* **cli:** ns doctor finds a tool the check needs that harness sessions cannot find or run ([#1131](https://github.com/noahdgrant/nightshift/issues/1131)) ([f869e97](https://github.com/noahdgrant/nightshift/commit/f869e97110a79e0e7f55fd36293c7a0a56befcf2))
* **cli:** ns init installs hooks that hold a supervising session to the ns-supervise rules ([#1138](https://github.com/noahdgrant/nightshift/issues/1138)) ([3209c3d](https://github.com/noahdgrant/nightshift/commit/3209c3d6ae21050daeb3f79c7cc04aa735f1cecc))
* **cli:** ns status --attention lists only what a person must do next ([#1137](https://github.com/noahdgrant/nightshift/issues/1137)) ([82785de](https://github.com/noahdgrant/nightshift/commit/82785de1a97e303104d1bedba00577bfa16961e9))
* **cli:** review has its own round cap, then hands the open findings to a person ([#1136](https://github.com/noahdgrant/nightshift/issues/1136)) ([822b49c](https://github.com/noahdgrant/nightshift/commit/822b49c075f0a0e436f8cbfb898ffeb9ba271f2f))
* **cli:** the build is given the coding standards, as the review is ([#1142](https://github.com/noahdgrant/nightshift/issues/1142)) ([eb6fdcc](https://github.com/noahdgrant/nightshift/commit/eb6fdcc747a1f9c68c0363ea39e3c30a32c431d6))
* **cli:** verify can defer a requirement to the change request's checks instead of getting stuck ([#1134](https://github.com/noahdgrant/nightshift/issues/1134)) ([2257b53](https://github.com/noahdgrant/nightshift/commit/2257b5381e6dee6c6b4cf6a42199e948b6633254))
* **verify:** carry an earlier PASS forward when the rework did not touch what its proof reads ([#1139](https://github.com/noahdgrant/nightshift/issues/1139)) ([96cdd16](https://github.com/noahdgrant/nightshift/commit/96cdd16df34c3ac3065b6992f9e848eae6b33aa7))


### Bug Fixes

* **cli:** a rebase conflict in ship caused by another unit's merge does not cost an attempt ([#1135](https://github.com/noahdgrant/nightshift/issues/1135)) ([9efa3ef](https://github.com/noahdgrant/nightshift/commit/9efa3ef49cc8111c47521fe099955ac5f0ac849f))
* **cli:** ns check, ns doctor and ns self install keep their familiar spellings ([#1149](https://github.com/noahdgrant/nightshift/issues/1149)) ([57dbc62](https://github.com/noahdgrant/nightshift/commit/57dbc6246e66dd503536e847c623be05705822d5))
* **cli:** read a check's verdict through light markdown and resume once for a missing one ([#1143](https://github.com/noahdgrant/nightshift/issues/1143)) ([bebb332](https://github.com/noahdgrant/nightshift/commit/bebb332b8e7d0f12313799b173d7d35d9d2eea85))
* **cli:** the unit is the same type in every line ns prints ([#1146](https://github.com/noahdgrant/nightshift/issues/1146)) ([0d4d964](https://github.com/noahdgrant/nightshift/commit/0d4d964a0a34f07c01e3cd748b98faa302e29178))


### Documentation

* **skills:** ns-supervise says how to start ns auto so it outlives the session ([#1141](https://github.com/noahdgrant/nightshift/issues/1141)) ([ff2f974](https://github.com/noahdgrant/nightshift/commit/ff2f974292f169d4f720062a0a1adf5b4b34250a))
* **skills:** sessions search the workspace, not the whole disk, and do not re-verify unchanged code ([#1147](https://github.com/noahdgrant/nightshift/issues/1147)) ([83f9a65](https://github.com/noahdgrant/nightshift/commit/83f9a65125d5dcea5e840354d248332b63fe0214))

## [0.11.0](https://github.com/noahdgrant/nightshift/compare/v0.10.0...v0.11.0) (2026-12-05)


### Features

* **cli:** a later review raises only defects its diff introduced and skips sessions that passed ([#1119](https://github.com/noahdgrant/nightshift/issues/1119)) ([072350c](https://github.com/noahdgrant/nightshift/commit/072350c9d4fdcc2dbff5eb904497b73f0f12f16a))
* **cli:** a review finding only the build summary must change to fix costs no build attempt ([#1126](https://github.com/noahdgrant/nightshift/issues/1126)) ([acdc91f](https://github.com/noahdgrant/nightshift/commit/acdc91f1d2d165baa65e9079ef19777b82da2120))
* **cli:** a second session confirms each review finding before it fails the review ([#1125](https://github.com/noahdgrant/nightshift/issues/1125)) ([388a3e3](https://github.com/noahdgrant/nightshift/commit/388a3e3779792db4fae8d6a7c1a162bbff4035d3))
* **cli:** grade a unit whose change request a person merged ([#1122](https://github.com/noahdgrant/nightshift/issues/1122)) ([b1b663e](https://github.com/noahdgrant/nightshift/commit/b1b663ed97d3679f579820232b9daa41c2a5510b))
* **cli:** ns wait blocks until a unit needs attention and prints the move ([#1129](https://github.com/noahdgrant/nightshift/issues/1129)) ([19f78c3](https://github.com/noahdgrant/nightshift/commit/19f78c35a26757adc8b4b54e51e0792f56699417))
* **cli:** sessions are shown the unit's comments from the team, not only its description ([#1121](https://github.com/noahdgrant/nightshift/issues/1121)) ([cb2a6e3](https://github.com/noahdgrant/nightshift/commit/cb2a6e335d6cf4b36684a336e2b1ba0906fe3d56))


### Bug Fixes

* **cli:** a return from ship that leaves the code unchanged does not verify and review it again ([#1127](https://github.com/noahdgrant/nightshift/issues/1127)) ([111f96e](https://github.com/noahdgrant/nightshift/commit/111f96ec05049ea9862c7a354b151ca085dae25e))
* **cli:** record a Claude Code session's output tokens from its final usage ([#1117](https://github.com/noahdgrant/nightshift/issues/1117)) ([b60cb82](https://github.com/noahdgrant/nightshift/commit/b60cb824c6627cd8039d2ee35a5fd76cd5f3092a))
* **cli:** ship reruns failed checks once and does not blame the code for a CI failure ([#1120](https://github.com/noahdgrant/nightshift/issues/1120)) ([6fb7f1e](https://github.com/noahdgrant/nightshift/commit/6fb7f1e0cbde598ab1e1d1f1212847aa78d87c6a))
* **evals:** the default rubrics fail a grade of 0.6 ([#1123](https://github.com/noahdgrant/nightshift/issues/1123)) ([9376836](https://github.com/noahdgrant/nightshift/commit/937683685b06f925fcd9c10f75d4abdb52b9a391))

## [0.10.0](https://github.com/noahdgrant/nightshift/compare/v0.9.0...v0.10.0) (2026-12-02)


### Features

* **cli:** ns triage records its reason on the unit ([#1090](https://github.com/noahdgrant/nightshift/issues/1090)) ([1db6f4b](https://github.com/noahdgrant/nightshift/commit/1db6f4b0283dca777be449eb9c55e5f609073292))


### Bug Fixes

* **cli:** ship opens the change request with the commit subject, not the unit title ([#1091](https://github.com/noahdgrant/nightshift/issues/1091)) ([35da18b](https://github.com/noahdgrant/nightshift/commit/35da18ba248998afb4328648c84e017a393dbc36))
* **cli:** ship waits 5 minutes for the first check, not 2 ([#1094](https://github.com/noahdgrant/nightshift/issues/1094)) ([e8637d4](https://github.com/noahdgrant/nightshift/commit/e8637d44e148d74e6d1724f0bc17035cc181cc4c))

## [0.9.0](https://github.com/noahdgrant/nightshift/compare/v0.8.1...v0.9.0) (2026-11-19)


### Features

* **cli:** a move's event says what the state produced ([#1078](https://github.com/noahdgrant/nightshift/issues/1078)) ([4f156af](https://github.com/noahdgrant/nightshift/commit/4f156af90ce301b32976d792115a48d4f7a5b395))
* **cli:** ns prints progress inside a state, so a parent session can tell a working harness from a hung one ([#1079](https://github.com/noahdgrant/nightshift/issues/1079)) ([07d4dbb](https://github.com/noahdgrant/nightshift/commit/07d4dbb069fecb6ad238210202ad40dd8a2f96ed))
* **cli:** ns runs a command when a unit is stuck, waits for a human or merges ([#1076](https://github.com/noahdgrant/nightshift/issues/1076)) ([1b3b168](https://github.com/noahdgrant/nightshift/commit/1b3b1680b5200b11b4103c9eb3c44d3093ed85a9))
* **cli:** ns status &lt;unit&gt; shows why a unit stopped, its attempt, its checks and what a person must do ([#1073](https://github.com/noahdgrant/nightshift/issues/1073)) ([1e0a2f0](https://github.com/noahdgrant/nightshift/commit/1e0a2f04488414dcaa5e0b5487e997a8ef11514c))
* **cli:** ns status says whether a unit is being run right now ([#1072](https://github.com/noahdgrant/nightshift/issues/1072)) ([ef6ea26](https://github.com/noahdgrant/nightshift/commit/ef6ea26b46bc67655e157b94992cc1b13fd59879))
* **cli:** the tokens of a unit and a night are visible while they run ([#1080](https://github.com/noahdgrant/nightshift/issues/1080)) ([09a3685](https://github.com/noahdgrant/nightshift/commit/09a36851c4c02cdab124d05b0fcd3011499d02fd))
* **skills:** a cli-design skill ([#1070](https://github.com/noahdgrant/nightshift/issues/1070)) ([b3a35ff](https://github.com/noahdgrant/nightshift/commit/b3a35ffb24d45405ad5ba892cc2a9fd793b65717))
* **skills:** a skill for the session that drives ns ([#1074](https://github.com/noahdgrant/nightshift/issues/1074)) ([1495a1a](https://github.com/noahdgrant/nightshift/commit/1495a1ad079e6a7896a27b8fded75733325de933))
* **skills:** an architecture-design skill ([#1065](https://github.com/noahdgrant/nightshift/issues/1065)) ([e242dff](https://github.com/noahdgrant/nightshift/commit/e242dff8509f42cf9c67bee744440ec01183a0ab))
* **skills:** an ns-supervise skill for the session that drives ns ([1495a1a](https://github.com/noahdgrant/nightshift/commit/1495a1ad079e6a7896a27b8fded75733325de933))


### Documentation

* **cli:** document the events ns prints as a contract, and give ns log a --json ([#1075](https://github.com/noahdgrant/nightshift/issues/1075)) ([27a3c46](https://github.com/noahdgrant/nightshift/commit/27a3c4680828ea91e756a1a68fdab07167c5ea69))
* **skills:** ns-tdd says tests do not depend on each other or on timing ([#1086](https://github.com/noahdgrant/nightshift/issues/1086)) ([58bd818](https://github.com/noahdgrant/nightshift/commit/58bd818369260501ef857766813edd7055d25f70))

## [0.8.1](https://github.com/noahdgrant/nightshift/compare/v0.8.0...v0.8.1) (2026-11-11)


### Bug Fixes

* **cli:** a test no longer fails once the version moves past the repository's pin ([#1050](https://github.com/noahdgrant/nightshift/issues/1050)) ([db027a2](https://github.com/noahdgrant/nightshift/commit/db027a24e71b1ab453c684621e9b80479a6e28ae)), closes [#1049](https://github.com/noahdgrant/nightshift/issues/1049)

## [0.8.0](https://github.com/noahdgrant/nightshift/compare/v0.7.1...v0.8.0) (2026-11-11)


### Features

* **cli:** a grade records the models and token use of the sessions it graded, and ns grades splits by model ([#1038](https://github.com/noahdgrant/nightshift/issues/1038)) ([da68c00](https://github.com/noahdgrant/nightshift/commit/da68c0066bfad93e595900b5a5d2cbdbee458d73))
* **cli:** a runner starts ns unattended on a schedule ([#1041](https://github.com/noahdgrant/nightshift/issues/1041)) ([148491a](https://github.com/noahdgrant/nightshift/commit/148491a3f46b496f60931507599048f715a6b999))
* **cli:** ns eval covers the verify skill ([#1042](https://github.com/noahdgrant/nightshift/issues/1042)) ([e0b7d20](https://github.com/noahdgrant/nightshift/commit/e0b7d20c3923d9fba5e990c3f97d8c1ecc830715))
* **cli:** ns eval replays past units on another model and shows quality against cost ([#1044](https://github.com/noahdgrant/nightshift/issues/1044)) ([81aa8cf](https://github.com/noahdgrant/nightshift/commit/81aa8cf89babfbebdf8859a51f4efaffabdea95a))
* **cli:** ns eval suggests merged units worth keeping as review cases ([#1043](https://github.com/noahdgrant/nightshift/issues/1043)) ([7e73ae5](https://github.com/noahdgrant/nightshift/commit/7e73ae5d9414b84b9702c64761e7a93491a254e8))
* **cli:** ns grades shows cycle time and cost for each unit ([#1039](https://github.com/noahdgrant/nightshift/issues/1039)) ([15891d8](https://github.com/noahdgrant/nightshift/commit/15891d8b6da22f24d2b514866ff1c11ef67ed725))
* **cli:** ns grades shows cycle time and token cost for each week of merged units ([15891d8](https://github.com/noahdgrant/nightshift/commit/15891d8b6da22f24d2b514866ff1c11ef67ed725))
* **cli:** ns grades shows what share of a unit's tokens the retrospective takes ([#1040](https://github.com/noahdgrant/nightshift/issues/1040)) ([5b4fe3e](https://github.com/noahdgrant/nightshift/commit/5b4fe3efa35c7917a435ee36b7dbda273d44a9ac))
* **skills:** a ci-design skill, and ns init writes the title check ([#1046](https://github.com/noahdgrant/nightshift/issues/1046)) ([0948ef2](https://github.com/noahdgrant/nightshift/commit/0948ef269a5c04c83aa16f5b2293e3cb6fa5978d))


### Bug Fixes

* **cli:** a usage limit on the harness is waited out, not retried for seconds ([#1036](https://github.com/noahdgrant/nightshift/issues/1036)) ([b9eeda6](https://github.com/noahdgrant/nightshift/commit/b9eeda64aa77fc368a642f228ae6dbc82c75372d))
* **cli:** the retrospective keeps its grades when a transcript is unreadable, and two small slips ([#1048](https://github.com/noahdgrant/nightshift/issues/1048)) ([56e913e](https://github.com/noahdgrant/nightshift/commit/56e913eee67b3d4624402fafebd9ba24667889f0)), closes [#1047](https://github.com/noahdgrant/nightshift/issues/1047)

## [0.7.1](https://github.com/noahdgrant/nightshift/compare/v0.7.0...v0.7.1) (2026-11-10)


### Bug Fixes

* **cli:** the closes-unit workflow leaves no cancelled run, so requiring its check does not block a merge ([#1032](https://github.com/noahdgrant/nightshift/issues/1032)) ([0c6370f](https://github.com/noahdgrant/nightshift/commit/0c6370f638d5737bb895e0e039952733e74507bc))

## [0.7.0](https://github.com/noahdgrant/nightshift/compare/v0.6.0...v0.7.0) (2026-11-09)


### Features

* **cli:** a repository sets how long ship waits for CI in nightshift.toml ([#1028](https://github.com/noahdgrant/nightshift/issues/1028)) ([0f28097](https://github.com/noahdgrant/nightshift/commit/0f280978522f6d3414ea135400d98f50b6e48774))
* **cli:** a retrospective state after ship grades a merged unit on one rubric ([#973](https://github.com/noahdgrant/nightshift/issues/973)) ([529efd8](https://github.com/noahdgrant/nightshift/commit/529efd81c23214c149fd71e689340ef3577451af))
* **cli:** ns eval add turns a merged change that carried a defect into a review case ([#995](https://github.com/noahdgrant/nightshift/issues/995)) ([1e38824](https://github.com/noahdgrant/nightshift/commit/1e38824af8481c57dd83efae6bc44748104eb34a))
* **cli:** ns grades shows each rubric's pass rate per week and per ns version ([#975](https://github.com/noahdgrant/nightshift/issues/975)) ([e182c53](https://github.com/noahdgrant/nightshift/commit/e182c53e41d6f697064f4682439851ba8e177201))
* **cli:** ns grades shows how long changes wait for a person ([#996](https://github.com/noahdgrant/nightshift/issues/996)) ([38ca556](https://github.com/noahdgrant/nightshift/commit/38ca556b7adcf9629ca925564d43057b0d363bbe))
* **cli:** ns improve files a unit for a cause that three graded units failed on ([#977](https://github.com/noahdgrant/nightshift/issues/977)) ([f957b3e](https://github.com/noahdgrant/nightshift/commit/f957b3e9892344347a7a4df83b963d9f3ad99083))
* **cli:** ns-review reads the repository's own page on what review should look hardest at and leave out ([#992](https://github.com/noahdgrant/nightshift/issues/992)) ([4850cbe](https://github.com/noahdgrant/nightshift/commit/4850cbea7be5f9d996b570c62f77df88a6e0b5bb)), closes [#982](https://github.com/noahdgrant/nightshift/issues/982)
* **cli:** review re-reads only what changed since the last round and flags a whole class of mistake at once ([#991](https://github.com/noahdgrant/nightshift/issues/991)) ([0b3016e](https://github.com/noahdgrant/nightshift/commit/0b3016ecad153202d706683697baac759e93027d))
* **cli:** the retrospective grades four default rubrics and a repository's own ([#974](https://github.com/noahdgrant/nightshift/issues/974)) ([4dff4b3](https://github.com/noahdgrant/nightshift/commit/4dff4b3cc17175842d793eb61e5bb44210d30ca2))
* **skills:** a service-design skill that design, build and review use for a network service ([#980](https://github.com/noahdgrant/nightshift/issues/980)) ([e765e44](https://github.com/noahdgrant/nightshift/commit/e765e44afeb77fb21b4c5f3e658f482aa12c38c8))
* **skills:** build and verify say which instructions they had to work around ([#967](https://github.com/noahdgrant/nightshift/issues/967)) ([ace7d18](https://github.com/noahdgrant/nightshift/commit/ace7d18cd1987075a3278340581ce1eed47efd8f))
* **skills:** build ends its summary with what a person must be able to defend ([#969](https://github.com/noahdgrant/nightshift/issues/969)) ([456c4e3](https://github.com/noahdgrant/nightshift/commit/456c4e3558685929368a00028b979a54ef4f2098))
* **skills:** Defend this in the build summary also says how to undo the change ([#993](https://github.com/noahdgrant/nightshift/issues/993)) ([cc73369](https://github.com/noahdgrant/nightshift/commit/cc7336997309f01bace0c6b4dbfe97d8f3dfd2d6))
* **skills:** ns-whiteboard-defence answers why something was built that way and how it works from the record ([#994](https://github.com/noahdgrant/nightshift/issues/994)) ([bcc834f](https://github.com/noahdgrant/nightshift/commit/bcc834f65fdafcb9e2b252743178bd44c003cd28))
* **skills:** review says which fix level would remove a finding's whole category ([#970](https://github.com/noahdgrant/nightshift/issues/970)) ([a66754e](https://github.com/noahdgrant/nightshift/commit/a66754e52d375c41ca37aeac4e7c85e307979a7b))


### Bug Fixes

* **cli:** ns doctor counts a branch ruleset as protection and checks that it requires the closes-unit check ([#1027](https://github.com/noahdgrant/nightshift/issues/1027)) ([af36888](https://github.com/noahdgrant/nightshift/commit/af36888dbd80dda1ab15d798ee8fba08d56bb884))
* **cli:** ns init sets the description of the labels it owns, including a renamed one ([#956](https://github.com/noahdgrant/nightshift/issues/956)) ([7300fa9](https://github.com/noahdgrant/nightshift/commit/7300fa9d52f1c04051d0179e348ff885a546ed1d))
* **cli:** ns sync keeps the skills it writes through a symlinked skills folder out of the repository's changes ([#1026](https://github.com/noahdgrant/nightshift/issues/1026)) ([706266f](https://github.com/noahdgrant/nightshift/commit/706266f311a377e5c880e89a18f93aa3efe6b56b))
* **cli:** ns upgrade and ns init from a worktree say which checkout they changed ([#968](https://github.com/noahdgrant/nightshift/issues/968)) ([cd79f6a](https://github.com/noahdgrant/nightshift/commit/cd79f6ac9727ea73e5c53df2ed1b6b1d2e5f43a7))
* **cli:** say how to run the built ns against the fake gh, and name GH_TOKEN in the error ([#1005](https://github.com/noahdgrant/nightshift/issues/1005)) ([844df76](https://github.com/noahdgrant/nightshift/commit/844df76e179d83d6791f9e4a53014ade5b41c076))
* **cli:** sessions started under NS_DEV use the ns that started them ([#1021](https://github.com/noahdgrant/nightshift/issues/1021)) ([2bac455](https://github.com/noahdgrant/nightshift/commit/2bac4553e8161d87459c79a664a601a4e5d51472))
* **cli:** ship opens a new change request when the only one for the branch is closed ([#1020](https://github.com/noahdgrant/nightshift/issues/1020)) ([45ab25a](https://github.com/noahdgrant/nightshift/commit/45ab25ad5273266976b1d977bb395c6fac778915))
* **cli:** the closes-unit check skips a release change request by its branch, not by a label ([#988](https://github.com/noahdgrant/nightshift/issues/988)) ([79e64e3](https://github.com/noahdgrant/nightshift/commit/79e64e35f64b142152b40384372a9f7e4e1d7605))
* **skills:** an unproven Should or Could does not stick a unit in verification ([#1019](https://github.com/noahdgrant/nightshift/issues/1019)) ([9f27577](https://github.com/noahdgrant/nightshift/commit/9f275772ddc85d9ed3c07ac711703b8417ba46ba))
* **skills:** verify builds outside the workspace into an output directory outside it ([#972](https://github.com/noahdgrant/nightshift/issues/972)) ([3ef0607](https://github.com/noahdgrant/nightshift/commit/3ef060787b9b7c30f271a8e8624d25adc4b36f53))


### Documentation

* add the nightshift logo ([#978](https://github.com/noahdgrant/nightshift/issues/978)) ([08a37d4](https://github.com/noahdgrant/nightshift/commit/08a37d413fb017bf5db71f650839032069bed243))
* **repo:** add the Lloyd talk on factories that improve themselves to research ([#1004](https://github.com/noahdgrant/nightshift/issues/1004)) ([b078010](https://github.com/noahdgrant/nightshift/commit/b0780108e80b6a8d4b1635e4692f9dbd815ce01a))
* **repo:** keep research sources and a youtube-transcript dev skill ([#990](https://github.com/noahdgrant/nightshift/issues/990)) ([dd344b9](https://github.com/noahdgrant/nightshift/commit/dd344b9290143a30e90cd145634e0311cd2fd6b9))

## [0.6.0](https://github.com/noahdgrant/nightshift/compare/v0.5.0...v0.6.0) (2026-11-08)


### Features

* **cli:** a change inside a human-review region holds the merge for a human ([#944](https://github.com/noahdgrant/nightshift/issues/944)) ([0eb3463](https://github.com/noahdgrant/nightshift/commit/0eb3463b8fd0cc8b70801a82dfa360d3b47521ae))
* **cli:** ns check fails on unbalanced or nested human-review markers ([#943](https://github.com/noahdgrant/nightshift/issues/943)) ([4098754](https://github.com/noahdgrant/nightshift/commit/40987547ea5b8882f49ad6d875e67f39b07e5ece))
* **cli:** ns doctor checks a repository is ready for ns ([#927](https://github.com/noahdgrant/nightshift/issues/927)) ([9db765e](https://github.com/noahdgrant/nightshift/commit/9db765e9c4e12317617be805e337f8c57fe5dd01))
* **cli:** ns init asks for the repository's checks command and writes .nightshift/check ([#940](https://github.com/noahdgrant/nightshift/issues/940)) ([1f69bb1](https://github.com/noahdgrant/nightshift/commit/1f69bb1b9191f1c5b24db4f16dc2e3ce216b85ec))
* **cli:** ns init installs the closes-unit check in a repository ([#925](https://github.com/noahdgrant/nightshift/issues/925)) ([53fe99a](https://github.com/noahdgrant/nightshift/commit/53fe99acc90fcc2db1db1a83a125496a1a02fc41))
* **cli:** ns init scaffolds docs/agents/ for the stack, how to run, and labels ([#941](https://github.com/noahdgrant/nightshift/issues/941)) ([1f15107](https://github.com/noahdgrant/nightshift/commit/1f151073708c12ab61a33111bd7afb556ca26b80))
* **cli:** ns init writes AGENTS.md and CLAUDE.md when the repository has neither ([#928](https://github.com/noahdgrant/nightshift/issues/928)) ([df70683](https://github.com/noahdgrant/nightshift/commit/df7068332d5517b8c910e98268c11ee3686bdbf2))
* **cli:** ns takes over a change request a person opened for a stuck unit ([#952](https://github.com/noahdgrant/nightshift/issues/952)) ([da6789d](https://github.com/noahdgrant/nightshift/commit/da6789d1974e897d0384e3c80c39fcbdb3112446))
* **cli:** the coding standards ship with ns as one document that repositories point to ([#924](https://github.com/noahdgrant/nightshift/issues/924)) ([a2c0449](https://github.com/noahdgrant/nightshift/commit/a2c04491ce5cf1481294290964cee4c86fcc40ba))
* **cli:** the merge policy starts closed in a repository that has not chosen one ([#923](https://github.com/noahdgrant/nightshift/issues/923)) ([2fa2ed3](https://github.com/noahdgrant/nightshift/commit/2fa2ed31c67de9636270105d90c69482f13eb291))
* **cli:** the review is given the repository's coding standards ([#937](https://github.com/noahdgrant/nightshift/issues/937)) ([c413e8d](https://github.com/noahdgrant/nightshift/commit/c413e8d61f595cd009a7f7653865ad9f3407d5cd))
* **cli:** the shipped coding standards are one committed file, kept current by ns sync ([#936](https://github.com/noahdgrant/nightshift/issues/936)) ([8f41e76](https://github.com/noahdgrant/nightshift/commit/8f41e76195ca43a57d240150669248316d96aa01))
* **skills:** review checks that what a committed file names exists in a fresh checkout ([#934](https://github.com/noahdgrant/nightshift/issues/934)) ([53bf941](https://github.com/noahdgrant/nightshift/commit/53bf94109b022a5e9d0ab2ae6a8eccfa142f84f8))


### Bug Fixes

* **cli:** a build that leaves two commits is squashed by the build agent and does not cost an attempt ([#949](https://github.com/noahdgrant/nightshift/issues/949)) ([379f250](https://github.com/noahdgrant/nightshift/commit/379f25056ba48e31355546231a3b3b2c6d302f1e))
* **cli:** a unit refreshed onto a moved base is judged against the base it now sits on ([#935](https://github.com/noahdgrant/nightshift/issues/935)) ([e9a0c5e](https://github.com/noahdgrant/nightshift/commit/e9a0c5ef1817b094147eaaef873f861d6f6bd4b5))
* **cli:** an empty list of units from the forge is asked for again ([#909](https://github.com/noahdgrant/nightshift/issues/909)) ([870afec](https://github.com/noahdgrant/nightshift/commit/870afec3209c28f33477bb01bd769e5d00737276))
* **skills:** the define step shows the spec in the conversation and asks for approval ([3c12f30](https://github.com/noahdgrant/nightshift/commit/3c12f3059747d84d343f65d7e79487b2be87344d))
* **skills:** the define step tells the session to write the spec to a file, not to the unit ([#951](https://github.com/noahdgrant/nightshift/issues/951)) ([3c12f30](https://github.com/noahdgrant/nightshift/commit/3c12f3059747d84d343f65d7e79487b2be87344d))


### Refactoring

* **cli:** a unit waiting for a human merge is told apart from a stuck unit ([#950](https://github.com/noahdgrant/nightshift/issues/950)) ([2e3fe89](https://github.com/noahdgrant/nightshift/commit/2e3fe89a0dde0bc386779a71a6dca83de4602fed))
* **cli:** the closes-unit workflow ns init writes is the one this repository runs ([#942](https://github.com/noahdgrant/nightshift/issues/942)) ([ef76ddc](https://github.com/noahdgrant/nightshift/commit/ef76ddcfdfa215871d32593688c4fb2b42821d94))

## [0.5.0](https://github.com/noahdgrant/nightshift/compare/v0.4.0...v0.5.0) (2026-10-22)


### Features

* **cli:** a unit waiting for a human merge is refreshed against main by ns run ([#907](https://github.com/noahdgrant/nightshift/issues/907)) ([1b372ee](https://github.com/noahdgrant/nightshift/commit/1b372ee71dd610e3b145b9ac12cb2eed903d82bc))
* **cli:** an inconclusive verification runs again, then sticks the unit for a human ([#888](https://github.com/noahdgrant/nightshift/issues/888)) ([748bba6](https://github.com/noahdgrant/nightshift/commit/748bba6b2edac8e0f3f2c7f8e2b4cafdd8b03309))
* **cli:** ns triage records the issues a unit is blocked by ([#898](https://github.com/noahdgrant/nightshift/issues/898)) ([a6ff09d](https://github.com/noahdgrant/nightshift/commit/a6ff09d5dd5e3c621fb2caae54d5a98f783f7a7a))
* **cli:** pick the model each step uses in nightshift.toml ([#904](https://github.com/noahdgrant/nightshift/issues/904)) ([f96dea2](https://github.com/noahdgrant/nightshift/commit/f96dea2ff374200f2aa798bb3b3a4f2d6dbdb18c))
* **cli:** read GitHub's blocked-by relationship in ns auto and ns run ([#895](https://github.com/noahdgrant/nightshift/issues/895)) ([4001d46](https://github.com/noahdgrant/nightshift/commit/4001d464c319e225145250994c8a4943fb398f41))
* **cli:** review runs one, three or six sessions, each on its own areas ([#894](https://github.com/noahdgrant/nightshift/issues/894)) ([e15721f](https://github.com/noahdgrant/nightshift/commit/e15721fde41c90e618808f1cfbfcbfaf4b748169))
* **cli:** ship holds the merge lock from the rebase to the merge ([#906](https://github.com/noahdgrant/nightshift/issues/906)) ([290c3f0](https://github.com/noahdgrant/nightshift/commit/290c3f00b983dadaf6d26a0e7a18f1bdbe18ac84))
* **cli:** ship rebases the unit onto main and tests the result before merging ([#903](https://github.com/noahdgrant/nightshift/issues/903)) ([ffbbde5](https://github.com/noahdgrant/nightshift/commit/ffbbde533ca10cf0a659c47914a83e973165c14a))
* **cli:** transcripts older than a setting are deleted, a week by default ([#889](https://github.com/noahdgrant/nightshift/issues/889)) ([00528c0](https://github.com/noahdgrant/nightshift/commit/00528c008531e7a274d40e1009864350230fe05a))
* **cli:** use GitHub's native issue types where the repository has them ([#896](https://github.com/noahdgrant/nightshift/issues/896)) ([35f0a68](https://github.com/noahdgrant/nightshift/commit/35f0a68a516cc9cafb69d36e0ada3d77dc2be003))
* **skills:** fold the principles that answer real mistakes into the state skills ([#897](https://github.com/noahdgrant/nightshift/issues/897)) ([41f5859](https://github.com/noahdgrant/nightshift/commit/41f58598a07ff2ba1ed6291254b326c5ad01794c))


### Bug Fixes

* **cli:** remove a unit's lock file when its run ends ([#880](https://github.com/noahdgrant/nightshift/issues/880)) ([ec9c933](https://github.com/noahdgrant/nightshift/commit/ec9c93327fff385aac3d662d0f2c9787833d4f56))
* **cli:** the test forge for native types implements the new blocker method ([#899](https://github.com/noahdgrant/nightshift/issues/899)) ([62c7f23](https://github.com/noahdgrant/nightshift/commit/62c7f23bf46717a8a6fc8da73551b7599dbb8264))
* **cli:** triage failures count toward the failures-in-a-row stop ([#884](https://github.com/noahdgrant/nightshift/issues/884)) ([76535ad](https://github.com/noahdgrant/nightshift/commit/76535ad8c055be607dd3e2434c377028d27516ff))
* **skills:** ns-review states what it ran and what it only read ([#883](https://github.com/noahdgrant/nightshift/issues/883)) ([7f4ee36](https://github.com/noahdgrant/nightshift/commit/7f4ee363b82dbf05e07509fa507ce3b0507ad218))

## [0.4.0](https://github.com/noahdgrant/nightshift/compare/v0.3.0...v0.4.0) (2026-10-21)


### Features

* **cli:** a verification sees the previous verification and re-checks what failed ([#862](https://github.com/noahdgrant/nightshift/issues/862)) ([5d978f5](https://github.com/noahdgrant/nightshift/commit/5d978f5a192647939c7dca2442e7f1fd61561132))
* **cli:** keep each state's harness session and show it with ns log ([#873](https://github.com/noahdgrant/nightshift/issues/873)) ([31a8465](https://github.com/noahdgrant/nightshift/commit/31a8465c28063961b4741de50b039d80f41bca85))
* **cli:** merge only changes that touch no human_review path ([#872](https://github.com/noahdgrant/nightshift/issues/872)) ([9eee07e](https://github.com/noahdgrant/nightshift/commit/9eee07e0ba5e872269e5ff53d114393758eccdae))
* **cli:** ns assigns the unit and its change request to the account it runs as ([#868](https://github.com/noahdgrant/nightshift/issues/868)) ([87167c5](https://github.com/noahdgrant/nightshift/commit/87167c57fc58c437f5f3a6f934f27ced5dcbb064))
* **cli:** ns auto stops the night after units keep going wrong on the harness ([#861](https://github.com/noahdgrant/nightshift/issues/861)) ([c48e51b](https://github.com/noahdgrant/nightshift/commit/c48e51b9cc3886825f439374a3e521e02d4394e6))
* **cli:** ns eval review measures the review skill on known cases ([#874](https://github.com/noahdgrant/nightshift/issues/874)) ([d2bf77f](https://github.com/noahdgrant/nightshift/commit/d2bf77f71277adee4fcdf2aa9919ccaa8c17fe62))
* **cli:** the attempts a unit gets are a setting in nightshift.toml, three by default ([#878](https://github.com/noahdgrant/nightshift/issues/878)) ([692f39b](https://github.com/noahdgrant/nightshift/commit/692f39be43aad1de672ba0cba396b9b987335ead))


### Bug Fixes

* **cli:** resuming a unit stuck in a check with nothing changed goes back to build ([#863](https://github.com/noahdgrant/nightshift/issues/863)) ([adde79a](https://github.com/noahdgrant/nightshift/commit/adde79ab0849619d6f2fd5dd5f1d3c35b6e24e0a))

## [0.3.0](https://github.com/noahdgrant/nightshift/compare/v0.2.0...v0.3.0) (2026-10-21)


### Features

* **cli:** a review sees the findings of the previous review and says which are fixed ([#856](https://github.com/noahdgrant/nightshift/issues/856)) ([b4c3459](https://github.com/noahdgrant/nightshift/commit/b4c34594e3f7d8547825a18aeb924985ebe84d1c))
* **cli:** ns --version inside a pinned repository shows the version that runs there ([#848](https://github.com/noahdgrant/nightshift/issues/848)) ([a85fd95](https://github.com/noahdgrant/nightshift/commit/a85fd95fd2a2bd88ee87d6bc8fbf357b40d6b6c6))
* **cli:** ns status lists where each unit stands ([#854](https://github.com/noahdgrant/nightshift/issues/854)) ([9b8b219](https://github.com/noahdgrant/nightshift/commit/9b8b2191bf5b3d1d26dcd5809fab1336e62b8b3a))


### Bug Fixes

* **skills:** ns-verify fails a unit only for its requirements, not for a build claim it did not re-run ([#853](https://github.com/noahdgrant/nightshift/issues/853)) ([41401e1](https://github.com/noahdgrant/nightshift/commit/41401e12d1cc50c6a7c22c017d260bdb835e4455))

## [0.2.0](https://github.com/noahdgrant/nightshift/compare/v0.1.0...v0.2.0) (2026-10-21)


### Features

* **cli:** ns doctor checks the setup of a repository ([#840](https://github.com/noahdgrant/nightshift/issues/840)) ([42b5485](https://github.com/noahdgrant/nightshift/commit/42b548510a4207e07bcf5fb740163c439edd8a66))
* **cli:** ship gives the change request the unit's type, area and priority labels ([#844](https://github.com/noahdgrant/nightshift/issues/844)) ([49263aa](https://github.com/noahdgrant/nightshift/commit/49263aa6ff537c01ae333605ebd9a81e591387d1))


### Bug Fixes

* **cli:** clean up a finished unit once its change request has merged ([b527307](https://github.com/noahdgrant/nightshift/commit/b5273078b24bc46a492994d1ff1c3f7420747061))
* **cli:** nothing cleans up a unit after a human merges its change request ([#841](https://github.com/noahdgrant/nightshift/issues/841)) ([b527307](https://github.com/noahdgrant/nightshift/commit/b5273078b24bc46a492994d1ff1c3f7420747061))


### Documentation

* **repo:** add pin and sync to the glossary ([#837](https://github.com/noahdgrant/nightshift/issues/837)) ([4a4ac6d](https://github.com/noahdgrant/nightshift/commit/4a4ac6d1f255f3c561ddcb8a1eed66603d64d7b7))
* **repo:** the README says ns run stops before the first state, which it does not ([#845](https://github.com/noahdgrant/nightshift/issues/845)) ([c2c42bb](https://github.com/noahdgrant/nightshift/commit/c2c42bb57534b0d6df35164f67a577cbce602398))

## 0.1.0 (2026-10-19)


### Refactoring

* **repo:** replace the old nightshift with v2 and pin repositories to an ns version ([#830](https://github.com/noahdgrant/nightshift/issues/830)) ([4593c06](https://github.com/noahdgrant/nightshift/commit/4593c062fa47667fdfca4c97bb9fcd0b70db2b2f))
