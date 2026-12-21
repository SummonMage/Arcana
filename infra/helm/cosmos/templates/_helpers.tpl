{{/*
Expand the name of the chart.
*/}}
{{- define "cosmos.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
We truncate at 63 chars because some Kubernetes name fields are limited to
this (by the DNS naming spec). If release name contains chart name it will
be used as a full name.
*/}}
{{- define "cosmos.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "cosmos.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels.
*/}}
{{- define "cosmos.labels" -}}
helm.sh/chart: {{ include "cosmos.chart" . }}
{{ include "cosmos.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: arcana
{{- end }}

{{/*
Selector labels.
*/}}
{{- define "cosmos.selectorLabels" -}}
app.kubernetes.io/name: {{ include "cosmos.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
Create the name of the service account to use.
*/}}
{{- define "cosmos.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "cosmos.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
Fully qualified image name, falling back to the chart's appVersion when
image.tag is empty.
*/}}
{{- define "cosmos.image" -}}
{{- printf "%s:%s" .Values.image.repository (default .Chart.AppVersion .Values.image.tag) }}
{{- end }}

{{/*
True when the chart ConfigMap should be rendered (any non-secret config or
external-service reference is set).
*/}}
{{- define "cosmos.configMapEnabled" -}}
{{- $es := .Values.externalServices | default dict }}
{{- $db := $es.database | default dict }}
{{- $q := $es.queue | default dict }}
{{- $o := $es.objectStorage | default dict }}
{{- if or .Values.config $db.url $q.url $o.endpoint $o.bucket }}true{{- end }}
{{- end }}
