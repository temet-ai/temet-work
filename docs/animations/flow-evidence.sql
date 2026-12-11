-- Steps of TemeT's flow that overlap one stretch, and the titles of their issues.
-- Run by flow-evidence.mjs with  -v w0=<start epoch ms> -v w1=<end epoch ms>.
-- Source: temet_work.events, kinds StepEnded (every step the daemon recorded as finished,
-- with started_ms and ended_ms), IssueSynced (titles) and Merged. Only projects whose
-- repositories are public (temet-work, mike) are read, and steps whose result is lost are
-- left out. Issues already installed before w0 are left out.
with ended as (
  select distinct on (s->'issue'->>'project', s->'issue'->>'key', s->>'step', s->>'started_ms')
         s->'issue'->>'project' as project,
         s->'issue'->>'key' as key,
         (s->>'step')::int as step,
         s->>'stage' as stage,
         s->>'kind' as kind,
         s->>'machine' as machine,
         s->'result' ? 'lost' as lost,
         s->'body'->>'program' as program,
         (s->>'started_ms')::bigint as started_ms,
         (s->>'ended_ms')::bigint as ended_ms
    from (select position, body->'StepEnded'->'step' as s from temet_work.events where kind = 'StepEnded') e
   where s->'issue'->>'project' in ('temet-work', 'mike')
   order by s->'issue'->>'project', s->'issue'->>'key', s->>'step', s->>'started_ms', position desc
),
installed_before as (
  select project, key from ended where stage = 'install' and ended_ms < :w0
),
kept as (
  select e.* from ended e
   where e.ended_ms >= :w0 and e.started_ms <= :w1 and not e.lost
     and not exists (select 1 from installed_before i where i.project = e.project and i.key = e.key)
),
titles as (
  select distinct on (project, key) project, key, title from (
    select body->'IssueSynced'->'issue'->>'project' as project,
           body->'IssueSynced'->'issue'->>'key' as key,
           body->'IssueSynced'->>'title' as title,
           position
      from temet_work.events where kind = 'IssueSynced') t
   order by project, key, position desc
),
merged as (
  select body->'Merged'->'issue'->>'project' as project, body->'Merged'->'issue'->>'key' as key,
         (extract(epoch from at) * 1000)::bigint as at_ms
    from temet_work.events where kind = 'Merged'
)
select jsonb_pretty(jsonb_build_object(
  'merged', (select coalesce(jsonb_agg(to_jsonb(m)), '[]'::jsonb) from merged m
              where m.at_ms between :w0 and :w1
                and exists (select 1 from kept k where k.project = m.project and k.key = m.key)),
  'steps', (select jsonb_agg(to_jsonb(k) - 'lost' order by k.started_ms, k.project, k.key, k.step) from kept k),
  'titles', (select jsonb_object_agg(t.project || '#' || t.key, t.title)
               from titles t where exists (select 1 from kept k where k.project = t.project and k.key = t.key))
));
