-- Tách lượt Chạy thử khỏi lượt chạy thật trong lượng dùng AI (docs/09-core.md mục 9 "Chạy thử").
-- Chạy thử vẫn được đếm (tốn token thật) nhưng không tính vào hạn mức của agent.
ALTER TABLE ai_usage ADD COLUMN is_test boolean NOT NULL DEFAULT false;
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_chain_id_branch_id_agent_member_id_month_key;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_dims_key
    UNIQUE NULLS NOT DISTINCT (chain_id, branch_id, agent_member_id, month, is_test);
