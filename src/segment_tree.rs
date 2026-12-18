pub struct MaxSegmentTree {
    pub nodes: Vec<usize>,
    pub first_leaf: usize,
    pub len: usize,
}

impl MaxSegmentTree {
    pub fn new(values: &[usize]) -> Self {
        let len = values.len();
        let first_leaf = len.next_power_of_two();
        let mut nodes = vec![0; 2 * first_leaf];

        // Copy capacities into the leaves. Padding leaves have capacity 0.
        nodes[first_leaf..first_leaf + len].copy_from_slice(values);

        // Build from the leaves toward the root.
        for i in (1..first_leaf).rev() {
            nodes[i] = nodes[2 * i].max(nodes[2 * i + 1]);
        }

        Self {
            nodes,
            first_leaf,
            len,
        }
    }

    pub fn first_at_least(&self, size: usize) -> Option<usize> {
        if self.len == 0 || self.nodes[1] < size {
            return None;
        }

        let mut i = 1;
        while i < self.first_leaf {
            let left = 2 * i;
            if self.nodes[left] >= size {
                i = left;
            } else {
                i = left + 1;
            }
        }

        Some(i - self.first_leaf)
    }

    pub fn set(&mut self, index: usize, value: usize) {
        assert!(index < self.len);

        let mut i = self.first_leaf + index;
        self.nodes[i] = value;

        while i > 1 {
            i /= 2;
            self.nodes[i] = self.nodes[2 * i].max(self.nodes[2 * i + 1]);
        }
    }
}
