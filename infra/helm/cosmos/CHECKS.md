# cosmos chart — deployment checks

This file records the **actual** Kubernetes deployment check-suite for the
Cosmos chart, as required by `PLAN.md` box 750 ("Require the Kubernetes
deployment checks above before release"). The same suite is re-run for every
hosted service added in phase 6 (see `README.md` →
[Adding another hosted service](README.md#adding-another-hosted-service-phase-6)).

All commands were run against the `admin@kubecu` cluster context from the
repository root. Output below is verbatim (trimmed only where noted).

## 1. `helm lint --strict`

Strict lint passes for the default values and both example values files.

```console
$ helm lint --strict infra/helm/cosmos
==> Linting infra/helm/cosmos
[INFO] Chart.yaml: icon is recommended

1 chart(s) linted, 0 chart(s) failed

$ helm lint --strict infra/helm/cosmos -f infra/helm/cosmos/examples/production.yaml
==> Linting infra/helm/cosmos
[INFO] Chart.yaml: icon is recommended

1 chart(s) linted, 0 chart(s) failed

$ helm lint --strict infra/helm/cosmos -f infra/helm/cosmos/examples/smoke-test.yaml
==> Linting infra/helm/cosmos
[INFO] Chart.yaml: icon is recommended

1 chart(s) linted, 0 chart(s) failed
```

The `[INFO] Chart.yaml: icon is recommended` line is advisory only; no rule
fails. The strict schema (`values.schema.json`, `additionalProperties: false`)
is what makes `--strict` meaningful: unknown keys and wrong types are rejected.

## 2. `helm template` (render + schema validation)

Every configuration renders without error. The strict schema validates the
values during rendering. Manifest counts confirm the optional components are
gated correctly.

```console
$ helm template cosmos infra/helm/cosmos            # default values
exit=0   # rendered 4 manifests:
# Source: cosmos/templates/serviceaccount.yaml
# Source: cosmos/templates/service.yaml
# Source: cosmos/templates/deployment.yaml
# Source: cosmos/templates/tests/test-connection.yaml

$ helm template cosmos infra/helm/cosmos -f infra/helm/cosmos/examples/production.yaml
exit=0   # rendered 10 manifests:
# Source: cosmos/templates/networkpolicy.yaml
# Source: cosmos/templates/quota.yaml          # ResourceQuota
# Source: cosmos/templates/quota.yaml          # LimitRange
# Source: cosmos/templates/serviceaccount.yaml
# Source: cosmos/templates/configmap.yaml
# Source: cosmos/templates/service.yaml
# Source: cosmos/templates/deployment.yaml
# Source: cosmos/templates/hpa.yaml
# Source: cosmos/templates/ingress.yaml
# Source: cosmos/templates/tests/test-connection.yaml

$ helm template cosmos infra/helm/cosmos -f infra/helm/cosmos/examples/smoke-test.yaml
exit=0   # rendered 6 manifests:
# Source: cosmos/templates/quota.yaml          # ResourceQuota
# Source: cosmos/templates/quota.yaml          # LimitRange
# Source: cosmos/templates/serviceaccount.yaml
# Source: cosmos/templates/service.yaml
# Source: cosmos/templates/deployment.yaml
# Source: cosmos/templates/tests/test-connection.yaml
```

## 3. Install / upgrade / rollback on the cluster

The `cosmos` release is installed in namespace `cosmos-ci`. The release history
below is the real on-cluster evidence for the install → upgrade → rollback
checks (rollback verified earlier in the phase):

```console
$ helm history cosmos -n cosmos-ci
REVISION  UPDATED                  STATUS      CHART        APP VERSION  DESCRIPTION
1         Mon Dec 21 06:32:20 2026 superseded  cosmos-0.1.0 0.1.0        Install complete
2         Mon Dec 21 06:34:27 2026 superseded  cosmos-0.1.0 0.1.0        Upgrade complete
3         Mon Dec 21 06:35:03 2026 superseded  cosmos-0.1.0 0.1.0        Upgrade complete
4         Mon Dec 21 06:53:26 2026 superseded  cosmos-0.1.0 0.1.0        Rollback to 2
5         Mon Dec 21 06:53:32 2026 deployed    cosmos-0.1.0 0.1.0        Rollback to 3
```

- **Revision 1** — initial install.
- **Revisions 2–3** — in-place upgrades.
- **Revisions 4–5** — rollbacks (`helm rollback`), confirming a previous
  revision can be restored. Revision 5 is the currently deployed revision.

## 4. `helm test`

The chart's `test-connection` pod reaches the Service over cluster DNS and
passes:

```console
$ helm test cosmos -n cosmos-ci
NAME: cosmos
LAST DEPLOYED: Mon Dec 21 06:53:32 2026
NAMESPACE: cosmos-ci
STATUS: deployed
REVISION: 5
TEST SUITE:     cosmos-test-connection
Last Started:   Mon Dec 21 07:42:28 2026
Last Completed: Mon Dec 21 07:42:32 2026
Phase:          Succeeded
exit=0
```

## 5. Resource quota + limit-range verification

With `quota.enabled=true` the chart renders a `ResourceQuota` and a `LimitRange`
into the namespace. Both exist, and the running pod fits inside the budget:

```console
$ kubectl -n cosmos-ci get resourcequota,limitrange
NAME                         REQUEST                                                        LIMIT                                          AGE
resourcequota/cosmos-quota   pods: 1/10, requests.cpu: 100m/1, requests.memory: 128Mi/1Gi   limits.cpu: 500m/2, limits.memory: 512Mi/2Gi   50m

NAME                       CREATED AT
limitrange/cosmos-limits   2026-12-21T12:32:20Z
```

The `REQUEST` column is `used/hard`: the namespace is at `pods: 1/10`,
`requests.cpu: 100m/1`, `requests.memory: 128Mi/1Gi`, with caps at
`limits.cpu: 500m/2`, `limits.memory: 512Mi/2Gi`. The `LimitRange`
(`cosmos-limits`, type `Container`) sets `max: cpu 1 / memory 1Gi` and
`defaultRequest: cpu 100m / memory 128Mi`.

The deployed pod's effective compute matches the chart defaults exactly:

```console
$ kubectl -n cosmos-ci get deploy cosmos -o jsonpath='{.spec.template.spec.containers[0].resources}{"\n"}'
{"limits":{"cpu":"500m","memory":"512Mi"},"requests":{"cpu":"100m","memory":"128Mi"}}
```

`requests.cpu 100m ≤ 1`, `requests.memory 128Mi ≤ 1Gi`, `limits.cpu 500m ≤ 2`,
`limits.memory 512Mi ≤ 2Gi`, `pods 1 ≤ 10`, and the container's `500m/512Mi`
is within the limit-range `max: 1 / 1Gi` — so the workload is admitted and fits
the budget.

```console
$ kubectl -n cosmos-ci get deploy -o jsonpath='{range .items[*]}{.metadata.name}{"\t"}{.spec.template.spec.containers[0].image}{"\n"}{end}'
cosmos	docker.io/library/nginx:alpine

$ kubectl -n cosmos-ci get pods -o wide
NAME                     READY   STATUS    RESTARTS   AGE   IP             NODE    NOMINATED NODE   READINESS GATES
cosmos-d568c6846-s7jcd   1/1     Running   0          70m   10.244.1.134   node2   <none>           <none>
```

The deployed pod is `1/1 Running`.

## Final state

The `cosmos` release is left **deployed** in namespace `cosmos-ci` at
**revision 5** (the `examples/smoke-test.yaml` configuration: an `nginx:alpine`
placeholder image, quota + limit range enabled). The pod is running and
`helm test` passes. To deploy the real server image instead, follow
`README.md` → [Pointing the chart at the real server image](README.md#pointing-the-chart-at-the-real-server-image).

## Re-running the suite

```bash
helm lint --strict infra/helm/cosmos
helm lint --strict infra/helm/cosmos -f infra/helm/cosmos/examples/production.yaml
helm lint --strict infra/helm/cosmos -f infra/helm/cosmos/examples/smoke-test.yaml

helm template cosmos infra/helm/cosmos
helm template cosmos infra/helm/cosmos -f infra/helm/cosmos/examples/production.yaml
helm template cosmos infra/helm/cosmos -f infra/helm/cosmos/examples/smoke-test.yaml

helm test cosmos -n cosmos-ci
kubectl -n cosmos-ci get resourcequota,limitrange
```