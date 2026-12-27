-- A complete destination group has one MVCC snapshot. Concurrent CC/address/level edits
-- after this statement are ordered after this freeze, without a new thread lock protocol.
-- Parameters:
--   $1 = company_id (uuid)
--   $2 = run_id (uuid)
--   $3 = requested destinations (jsonb)
--   $4 = max_facts + 1 (bigint)
--   $5 = app_domain (text, nullable)
--   $6 = sender_principal_id (uuid, nullable; NULL for a system author)
WITH requested AS (
    SELECT item.kind, item.id, item.recipient, item.frozen
    FROM jsonb_to_recordset($3::jsonb) AS item(kind text, id uuid, recipient text, frozen boolean)
), run AS (
    SELECT r.channel_id, r.principal_id, r.thread_id, r.delivery_policy,
        r.knowledge_ceiling::smallint AS knowledge_ceiling,
        sender_agent.agent_id AS sender_agent_id
    FROM workflow_runs AS r
    LEFT JOIN principals AS sender_agent
      ON sender_agent.company_id = r.company_id AND sender_agent.id = $6::uuid AND sender_agent.kind = 'agent'
    WHERE r.company_id = $1 AND r.id = $2
), company AS (
    SELECT id, user_id, slug::text AS slug FROM companies WHERE id = $1
), resolved AS (
    SELECT requested.kind, requested.id, requested.recipient, requested.frozen,
        run.delivery_policy, run.knowledge_ceiling, run.sender_agent_id,
        CASE requested.kind
            WHEN 'channel' THEN target_channel.id IS NOT NULL
            WHEN 'user' THEN EXISTS (SELECT 1 FROM membership_of(requested.id, $1))
            WHEN 'reply' THEN source.associations = 1
            ELSE false
        END AS valid,
        target_channel.kind AS target_channel_kind,
        target_channel.department_id AS target_channel_unit_id,
        source.channel_id, source.target_principal_id, source.thread_id, source.audience,
        source.sender_identity, source.sender_email,
        COALESCE(source.in_room, false) AS in_room,
        relay_target.unit_id AS reply_relay_unit_id,
        (relay_target.is_relay IS TRUE) AS reply_is_relay
    FROM requested
    CROSS JOIN run
    CROSS JOIN company
    LEFT JOIN channels AS target_channel
      ON requested.kind = 'channel' AND target_channel.company_id = $1 AND target_channel.id = requested.id
    LEFT JOIN LATERAL (
        SELECT association.channel_id, association.principal_id AS target_principal_id,
            association.thread_id, message.audience,
            count(*) OVER () AS associations,
            -- A reply into a room thread is an internal room entry, not a release: the room's
            -- readers see it through their live levels (09R-P04-D1 D1.3).
            EXISTS (SELECT 1 FROM channels AS room WHERE room.company_id = $1
                AND room.id = association.channel_id AND room.kind = 'room') AS in_room,
            sender_part.participant_identity_id AS sender_identity,
            sender_part.sender_email
        FROM thread_messages AS association
        JOIN messages AS message
          ON (message.company_id, message.id) = (association.company_id, association.message_id)
        LEFT JOIN LATERAL (
            SELECT participant.participant_identity_id, identity.subject AS sender_email
            FROM message_participants AS participant
            JOIN participant_identities AS identity
              ON identity.company_id = participant.company_id
             AND identity.id = participant.participant_identity_id
             AND identity.transport = 'email'
            WHERE participant.company_id = $1 AND participant.message_id = message.id
              AND participant.kind = 'sender'
            ORDER BY participant.position
            LIMIT 1
        ) AS sender_part ON true
        WHERE requested.kind = 'reply' AND association.company_id = $1
          AND association.message_id = requested.id
          AND (run.channel_id IS NULL OR association.channel_id = run.channel_id)
          AND (run.principal_id IS NULL OR association.principal_id = run.principal_id)
          AND (run.thread_id IS NULL OR association.thread_id = run.thread_id)
        LIMIT 1
    ) AS source ON true
    LEFT JOIN LATERAL (
        -- Match an internal platform desk or agent address strictly against configured app_domain
        -- (never company.slug alone, never a room or person address).
        SELECT true AS is_relay,
            COALESCE(desk.department_id, home.department_id) AS unit_id
        FROM addresses AS address
        LEFT JOIN channels AS desk
          ON desk.company_id = address.company_id AND desk.id = address.channel_id
        LEFT JOIN principals AS target_agent
          ON target_agent.company_id = address.company_id AND target_agent.id = address.principal_id
         AND target_agent.kind = 'agent'
        LEFT JOIN department_members AS home
          ON home.company_id = target_agent.company_id AND home.agent_id = target_agent.agent_id
        WHERE requested.kind = 'reply'
          AND run.delivery_policy <> 'in_app_only'
          AND source.audience <> 'internal_only'
          AND NOT COALESCE(source.in_room, false)
          AND $5::text IS NOT NULL AND btrim($5::text) <> ''
          AND address.company_id = $1
          AND COALESCE(CASE WHEN requested.frozen THEN requested.recipient ELSE source.sender_email END, '') <> ''
          AND lower(CASE WHEN requested.frozen THEN requested.recipient ELSE source.sender_email END)
              = lower(address.slug::text || '@' || company.slug || '.' || lower(btrim($5::text)))
          AND ((address.channel_id IS NOT NULL AND desk.kind = 'desk')
            OR (address.principal_id IS NOT NULL AND target_agent.id IS NOT NULL))
        LIMIT 1
    ) AS relay_target ON true
), receivers AS (
    -- Direct writes to a desk channel (`message.send` kind='channel') apply the desk's request
    -- allowance regardless of delivery_policy; rooms and in-app/internal replies stay 'internal'.
    SELECT COALESCE(valid, false) AS valid, 'internal'::text AS clearance,
        NULL::uuid AS user_id, NULL::uuid AS identity_id,
        NULL::uuid AS channel_id, NULL::uuid AS target_principal_id, NULL::uuid AS thread_id,
        frozen, recipient, NULL::smallint AS relay_limit
    FROM resolved
    WHERE (kind = 'channel' AND COALESCE(target_channel_kind, '') <> 'desk')
       OR (kind <> 'channel' AND delivery_policy = 'in_app_only')
       OR (kind = 'reply' AND (audience = 'internal_only' OR in_room))
    UNION ALL
    SELECT COALESCE(valid, false), 'relay'::text, NULL::uuid, NULL::uuid,
        NULL::uuid, NULL::uuid, NULL::uuid, frozen, recipient,
        LEAST(
            knowledge_ceiling,
            COALESCE(
                public.request_allowance($1, $6::uuid, public.run_asking_unit($1, $2, sender_agent_id), target_channel_unit_id),
                0::smallint
            )
        )::smallint
    FROM resolved
    WHERE kind = 'channel' AND target_channel_kind = 'desk'
    UNION ALL
    SELECT COALESCE(valid, false), 'relay'::text, NULL::uuid, NULL::uuid,
        NULL::uuid, NULL::uuid, NULL::uuid, frozen, recipient,
        CASE WHEN $6::uuid IS NULL THEN 0::smallint
             ELSE LEAST(
                 knowledge_ceiling,
                 COALESCE(
                     public.request_allowance($1, $6::uuid, public.run_asking_unit($1, $2, sender_agent_id), reply_relay_unit_id),
                     0::smallint
                 )
             )::smallint
        END
    FROM resolved
    WHERE kind = 'reply' AND reply_is_relay
    UNION ALL
    SELECT COALESCE(valid, false), 'email'::text, CASE WHEN kind = 'user' THEN id END,
        CASE WHEN kind = 'reply' THEN sender_identity END, NULL::uuid, NULL::uuid, NULL::uuid,
        frozen, recipient, NULL::smallint
    FROM resolved
    WHERE kind IN ('user', 'reply') AND delivery_policy <> 'in_app_only'
      AND (kind = 'user' OR (audience <> 'internal_only' AND NOT in_room AND NOT reply_is_relay))
    UNION ALL
    SELECT COALESCE(valid, false), 'thread'::text, NULL::uuid, NULL::uuid,
        channel_id, target_principal_id, thread_id, frozen, recipient, NULL::smallint
    FROM resolved
    WHERE kind = 'reply' AND audience <> 'internal_only' AND NOT in_room
      AND delivery_policy <> 'in_app_only' AND NOT reply_is_relay
    UNION ALL
    SELECT COALESCE(valid, false), 'relay_thread'::text, NULL::uuid, NULL::uuid,
        channel_id, target_principal_id, thread_id, frozen, recipient, NULL::smallint
    FROM resolved
    WHERE kind = 'reply' AND reply_is_relay
), facts AS (
    SELECT receiver.valid,
        CASE WHEN receiver.clearance = 'relay_thread' THEN 'thread'::text ELSE receiver.clearance END AS clearance,
        principal.kind, member.role AS membership,
        CASE WHEN receiver.clearance = 'relay' THEN receiver.relay_limit
             WHEN principal.kind = 'standin' THEN local.access_level::smallint
             ELSE member.access_level::smallint END AS access_level,
        COALESCE(company.user_id = principal.user_id, false) AS is_owner
    FROM receivers AS receiver
    CROSS JOIN company
    LEFT JOIN LATERAL (
        SELECT DISTINCT principal.kind, principal.user_id, principal.id
        FROM principals AS principal
        JOIN thread_principals AS party
          ON (party.company_id, party.principal_id) = (principal.company_id, principal.id)
        WHERE receiver.clearance IN ('thread', 'relay_thread')
          AND party.company_id = $1
          AND party.channel_id IS NOT DISTINCT FROM receiver.channel_id
          AND party.target_principal_id IS NOT DISTINCT FROM receiver.target_principal_id
          AND party.thread_id = receiver.thread_id
          AND principal.kind IN ('person', 'external', 'standin')
        UNION
        SELECT principal.kind, principal.user_id, principal.id
        FROM principals AS principal
        JOIN users AS account ON account.id = principal.user_id
        JOIN participant_identities AS identity ON identity.company_id = principal.company_id
            AND identity.principal_id = principal.id
        WHERE receiver.clearance = 'email' AND principal.company_id = $1
          AND account.email_verified_at IS NOT NULL AND identity.transport = 'email'
          AND identity.status = 'verified' AND lower(identity.subject) = lower(account.email)
          AND (NOT receiver.frozen OR lower(identity.subject) = lower(receiver.recipient))
          AND ((receiver.user_id IS NOT NULL AND principal.user_id = receiver.user_id)
            OR (receiver.identity_id IS NOT NULL AND identity.id = receiver.identity_id))
    ) AS principal ON true
    LEFT JOIN LATERAL membership_of(principal.user_id, $1) AS member ON true
    LEFT JOIN LATERAL (
        SELECT LEAST(local.access_level, sandbox.access_level_ceiling) AS access_level
        FROM sandbox_standins AS seat
        JOIN sandbox_companies AS sandbox ON sandbox.company_id=seat.company_id
        JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
        JOIN department_members AS local ON local.company_id=seat.company_id
            AND local.department_id=root.id AND local.principal_id=seat.principal_id
        WHERE seat.company_id=$1 AND seat.principal_id=principal.id AND local.access_level IS NOT NULL
    ) AS local ON principal.kind='standin'
    WHERE receiver.clearance <> 'relay_thread' OR principal.kind IS NOT NULL
)
SELECT DISTINCT valid, clearance, kind, membership, access_level, is_owner FROM facts LIMIT $4
